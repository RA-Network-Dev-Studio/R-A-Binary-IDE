
use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, Task, Window};
use crate::{
    i18n::{self, Language, TextKey},
    release::{
        self,
        sweeper::{self, SweepPlan, SweepReport},
        InstallPaths,
    },
    release_ui, theme,
    ui::{badge, button, card, dir_row, rim},
};
use std::{path::PathBuf, sync::mpsc, time::Duration};

enum Event {
    Progress(SweepReport),
    Finished(SweepReport),
}

struct Uninstall {
    language: Language,
    plan: Option<SweepPlan>,
    executable: PathBuf,
    report: SweepReport,
    busy: bool,
    complete: bool,
    error: Option<String>,
    poll: Option<Task<()>>,
}

impl Uninstall {
    fn new(plan: anyhow::Result<SweepPlan>, executable: PathBuf) -> Self {
        let (plan, error) = match plan {
            Ok(plan) => (Some(plan), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Self {
            language: Language::English,
            plan,
            executable,
            report: SweepReport::default(),
            busy: false,
            complete: false,
            error,
            poll: None,
        }
    }
    fn t(&self, key: TextKey) -> &'static str {
        i18n::display_text(self.language, key)
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.complete {
            return;
        }
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        if let Err(e) = std::thread::Builder::new()
            .name("ra-uninstall".into())
            .spawn(move || {
                let report = sweeper::sweep(&plan, |report| {
                    let _ = tx.send(Event::Progress(report.clone()));
                });
                let _ = tx.send(Event::Finished(report));
            })
        {
            self.error = Some(e.to_string());
            return;
        }
        self.busy = true;
        self.error = None;
        self.poll = Some(cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let mut events = Vec::new();
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            let done = view.update(cx, |view, cx| {
                for event in events {
                    match event {
                        Event::Progress(report) => view.report = report,
                        Event::Finished(report) => {
                            view.report = report;
                            view.busy = false;
                            view.complete = view.report.failures == 0;
                            if view.complete && view.plan.as_ref().is_some_and(|p| p.self_delete) {
                                if let Err(error) = release::schedule_self_delete(&view.executable)
                                {
                                    view.complete = false;
                                    view.error = Some(error.to_string());
                                }
                            }
                        }
                    }
                }
                if disconnected && view.busy {
                    view.busy = false;
                    view.error = Some("Cleanup worker stopped unexpectedly".into());
                }
                cx.notify();
                (!view.busy, view.complete)
            });
            match done {
                Ok((true, true)) => {
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let _ = view.update(cx, |_, cx| cx.quit());
                    break;
                }
                Ok((true, false)) | Err(_) => break,
                _ => {}
            }
        }));
    }
    fn metric(&self, key: TextKey, value: impl ToString) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_1()
            .p_2()
            .rounded(px(9.0))
            .border_1()
            .border_color(theme::glass_border())
            .bg(theme::alpha(theme::ACCENT_CYAN, 0x12))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::rgb(theme::TEXT_MUTED))
                    .child(self.t(key)),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child(value.to_string()),
            )
    }
}

impl Render for Uninstall {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rtl = self.language.is_rtl();
        let state_label = if self.complete {
            self.t(TextKey::PurgeDone)
        } else if self.busy {
            self.t(TextKey::PurgeRunning)
        } else if self.report.failures > 0 || self.error.is_some() {
            self.t(TextKey::PurgeFailed)
        } else {
            self.t(TextKey::UninstallTitle)
        };
        let mut content = card()
            .flex_1()
            .min_h_0()
            .gap_2()
            .p_3()
            .child(rim())
            .child(
                dir_row(rtl)
                    .items_center()
                    .gap_2()
                    .child(img(theme::logo_image()).size(px(44.)))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::rgb(theme::ACCENT_ROSE))
                    .child(self.t(TextKey::PurgeWarning)),
            )
            .child(
                div()
                    .id("purge-targets")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(theme::rgb(theme::BG_PRIMARY))
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_xs()
                            .child(self.t(TextKey::CleanupPaths)),
                    )
                    .children(
                        self.plan
                            .iter()
                            .flat_map(|plan| plan.targets())
                            .map(|path| {
                                div()
                                    .text_xs()
                                    .text_left()
                                    .child(path.display().to_string())
                            }),
                    ),
            )
            .child(
                dir_row(rtl)
                    .gap_1()
                    .child(self.metric(TextKey::FilesRemoved, self.report.files_removed))
                    .child(self.metric(TextKey::DirsRemoved, self.report.dirs_removed))
                    .child(self.metric(TextKey::BytesFreed, self.report.bytes_freed))
                    .child(self.metric(TextKey::Elapsed, format!("{} ms", self.report.elapsed_ms))),
            );
        if self.complete {
            content = content.child(release_ui::progress_bar(1.0, theme::ACCENT_EMERALD));
        }
        if self.report.registry_cleaned {
            content = content.child(
                dir_row(rtl).child(badge(self.t(TextKey::RegistryClean), theme::ACCENT_EMERALD)),
            );
        }
        if let Some(error) = self.error.as_ref().or_else(|| self.report.errors.first()) {
            content = content.child(
                div()
                    .text_xs()
                    .text_color(theme::rgb(theme::ACCENT_ROSE))
                    .child(error.clone()),
            );
        }
        content = content.child(
            dir_row(rtl)
                .justify_between()
                .child(
                    button(
                        "purge-start",
                        self.t(TextKey::PurgeButton),
                        theme::ACCENT_ROSE,
                        true,
                    )
                    .when(self.busy || self.complete, |b| b.opacity(0.4))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.start(cx);
                        cx.notify();
                    })),
                )
                .when(!self.busy, |row| {
                    row.child(
                        button(
                            "purge-close",
                            self.t(TextKey::Close),
                            theme::ACCENT_CYAN,
                            false,
                        )
                        .on_click(|_, _, cx| cx.quit()),
                    )
                }),
        );
        release_ui::shell(self.language)
            .child(release_ui::titlebar(
                "R&A Uninstall",
                self.language,
                self.busy,
                cx.listener(|_, _, window, cx| {
                    if let Some(mode) = crate::ui::window_chrome::theme_choice(theme::mode()) { theme::set_mode(mode); }
                    window.refresh();
                    cx.notify();
                }),
                cx.listener(|view, _, _, cx| {
                    if let Some(language) = crate::ui::window_chrome::language_choice(view.language) { view.language = language; }
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .child(content),
            )
    }
}

fn make_plan(executable: &std::path::Path, portable: bool) -> anyhow::Result<SweepPlan> {
    if portable {
        SweepPlan::portable(executable)
    } else {
        Ok(SweepPlan::installed(&InstallPaths::current()?, executable))
    }
}

#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    unsafe {
        AttachConsole(u32::MAX);
    }
}
#[cfg(not(windows))]
fn attach_parent_console() {}

fn direct(executable: &std::path::Path, portable: bool, silent: bool) -> anyhow::Result<()> {
    if !silent {
        attach_parent_console();
    }
    let plan = make_plan(executable, portable)?;
    let report = sweeper::sweep(&plan, |_| {});
    if !silent {
        println!(
            "Files: {} | Folders: {} | Bytes: {} | Registry: {} | Elapsed: {} ms",
            report.files_removed,
            report.dirs_removed,
            report.bytes_freed,
            report.registry_cleaned,
            report.elapsed_ms
        );
        for error in &report.errors {
            eprintln!("{error}");
        }
    }
    anyhow::ensure!(
        report.failures == 0,
        "Cleanup incomplete ({} errors)",
        report.failures
    );
    if plan.self_delete {
        release::schedule_self_delete(executable)?;
    }
    Ok(())
}

pub fn run() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .iter()
        .any(|arg| !matches!(arg.to_str(), Some("--purge" | "--silent" | "--portable")))
    {
        std::process::exit(2);
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(_) => std::process::exit(1),
    };
    let portable = args.iter().any(|arg| arg == "--portable");
    let silent = args.iter().any(|arg| arg == "--silent");
    if silent || args.iter().any(|arg| arg == "--purge") {
        if let Err(error) = direct(&executable, portable, silent) {
            if !silent {
                eprintln!("{error}");
            }
            std::process::exit(1);
        }
        return;
    }
    let plan = make_plan(&executable, portable);
    release_ui::run_window::<Uninstall>(
        "R&A Binary IDE Uninstall",
        540.,
        380.,
        move |window, cx| {
            let view = cx.entity().downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                view.update(cx, |view, _| !view.busy).unwrap_or(true)
            });
            Uninstall::new(plan, executable)
        },
    );
}
