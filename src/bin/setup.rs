#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{
    div, img, prelude::*, px, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Task, Window,
};
use ra_binary_ide::{
    i18n::{self, Language, TextKey},
    release::{self, InstallPaths, InstallProgress},
    release_ui, theme,
    ui::{badge, button, card, dir_row, rim},
};
use std::{path::PathBuf, sync::mpsc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Welcome,
    Comparison,
    Terms,
    Install,
}

enum Event {
    Progress(InstallProgress),
    Finished(anyhow::Result<()>),
}

struct Setup {
    language: Language,
    page: Page,
    accepted: bool,
    paths: Option<InstallPaths>,
    target: String,
    source: PathBuf,
    progress: Option<InstallProgress>,
    result: Option<Result<(), String>>,
    busy: bool,
    focus: FocusHandle,
    editing: bool,
    select_all: bool,
    poll: Option<Task<()>>,
}

impl Setup {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            view.update(cx, |view, _| !view.busy).unwrap_or(true)
        });
        let (paths, target, result) = match InstallPaths::current() {
            Ok(paths) => {
                let target = release::registry_install_location()
                    .unwrap_or_else(|| paths.default_install())
                    .to_string_lossy()
                    .into_owned();
                (Some(paths), target, None)
            }
            Err(e) => (None, String::new(), Some(Err(e.to_string()))),
        };
        let source = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from))
            .unwrap_or_default();
        Self {
            language: Language::English,
            page: Page::Welcome,
            accepted: false,
            paths,
            target,
            source,
            progress: None,
            result,
            busy: false,
            focus: cx.focus_handle(),
            editing: false,
            select_all: false,
            poll: None,
        }
    }
    fn next(&mut self) {
        self.page = match self.page {
            Page::Welcome => Page::Comparison,
            Page::Comparison => Page::Terms,
            Page::Terms if self.accepted => Page::Install,
            page => page,
        };
    }
    fn previous(&mut self) {
        if self.busy {
            return;
        }
        self.page = match self.page {
            Page::Welcome => Page::Welcome,
            Page::Comparison => Page::Welcome,
            Page::Terms => Page::Comparison,
            Page::Install => Page::Terms,
        };
        self.editing = false;
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.accepted || self.result.as_ref().is_some_and(Result::is_ok) {
            return;
        }
        let Some(paths) = self.paths.clone() else {
            return;
        };
        let source = self.source.clone();
        let destination = PathBuf::from(self.target.trim());
        let accepted = self.accepted;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("ra-install".into())
            .spawn(move || {
                let result =
                    release::install_payload(accepted, &source, &destination, &paths, |p| {
                        let _ = tx.send(Event::Progress(p));
                    });
                let _ = tx.send(Event::Finished(result));
            }) {
            Err(e) => {
                self.result = Some(Err(e.to_string()));
                return;
            }
            Ok(_) => {
                self.busy = true;
                self.progress = None;
                self.result = None;
                self.editing = false;
            }
        }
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
                        Event::Progress(progress) => view.progress = Some(progress),
                        Event::Finished(result) => {
                            view.busy = false;
                            view.result = Some(result.map_err(|e| e.to_string()));
                        }
                    }
                }
                if disconnected && view.busy {
                    view.busy = false;
                    view.result = Some(Err("Installation worker stopped unexpectedly".into()));
                }
                cx.notify();
                !view.busy
            });
            if !matches!(done, Ok(false)) {
                break;
            }
        }));
    }
    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || self.busy {
            return;
        }
        let key = &event.keystroke;
        if key.key == "enter" || key.key == "escape" {
            self.editing = false;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key.modifiers.secondary() && key.key == "a" {
            self.select_all = true;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let data = if key.modifiers.secondary() && key.key == "v" {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else if key.modifiers.control || key.modifiers.platform {
            return;
        } else if key.key == "backspace" || key.key == "delete" {
            Some(String::new())
        } else {
            key.key_char.clone()
        };
        if let Some(data) = data {
            if self.select_all {
                self.target.clear();
                self.select_all = false;
            } else if key.key == "backspace" || key.key == "delete" {
                self.target.pop();
            }
            self.target.extend(data.chars().filter(|c| !c.is_control()));
            self.result = None;
            cx.notify();
            cx.stop_propagation();
        }
    }
    fn browse(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.result.as_ref().is_some_and(Result::is_ok) { return; }
        let selected = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false, directories: true, multiple: false,
            prompt: Some(self.t(TextKey::InstallDirectory).into()),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = selected.await {
                if let Some(path) = paths.first() {
                    let path = if path.read_dir().ok().is_some_and(|mut entries| entries.next().is_some())
                        && !release::is_managed_install(path) {
                        path.join("R&A Binary IDE")
                    } else { path.clone() };
                    let _ = view.update(cx, |view, cx| {
                        view.target = path.to_string_lossy().into_owned();
                        view.result = None;
                        view.editing = false;
                        cx.notify();
                    });
                }
            }
        }).detach();
    }
    fn t(&self, key: TextKey) -> &'static str {
        i18n::display_text(self.language, key)
    }
    fn welcome(&self) -> Div {
        card()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(rim())
            .child(img(theme::logo_image()).size(px(112.0)))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(self.t(TextKey::SetupTitle)),
            )
            .child(badge(
                format!("v{}  ·  x86-64", env!("CARGO_PKG_VERSION")),
                theme::ACCENT_CYAN,
            ))
            .child(
                div()
                    .text_center()
                    .text_color(theme::rgb(theme::TEXT_MUTED))
                    .child(self.t(TextKey::SetupWelcomeNote)),
            )
    }
    fn comparison(&self) -> Div {
        let rtl = self.language.is_rtl();
        let row = |a: &str, b: &str, c: &str, header: bool| {
            dir_row(rtl)
                .gap_2()
                .px_2()
                .py_2()
                .border_b_1()
                .border_color(theme::glass_border())
                .child(
                    div()
                        .w(px(143.))
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(a.to_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme::rgb(if header {
                            theme::TEXT_PRIMARY
                        } else {
                            theme::ACCENT_EMERALD
                        }))
                        .child(b.to_owned()),
                )
                .child(div().flex_1().min_w_0().child(c.to_owned()))
        };
        card()
            .flex_1()
            .gap_2()
            .p_3()
            .child(rim())
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_lg()
                    .child(self.t(TextKey::WhyIde)),
            )
            .child(row(
                self.t(TextKey::Metric),
                self.t(TextKey::NativeIde),
                self.t(TextKey::WebIde),
                true,
            ))
            .child(row(
                self.t(TextKey::IdleRam),
                &format!("~38 MB · {}", self.t(TextKey::MemoryLess)),
                "650 MB – 1,200 MB",
                false,
            ))
            .child(row(
                self.t(TextKey::ColdStartup),
                &format!("< 120 ms · {}", self.t(TextKey::StartupFaster)),
                "2,500 – 5,000 ms",
                false,
            ))
            .child(row(
                self.t(TextKey::RenderingPipeline),
                self.t(TextKey::NativeGpu),
                "Chromium DOM / WebView",
                false,
            ))
            .child(row(
                self.t(TextKey::Capabilities),
                self.t(TextKey::NativeCapabilities),
                self.t(TextKey::WebCapabilities),
                false,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::rgb(theme::TEXT_MUTED))
                    .child(self.t(TextKey::BenchmarkNote)),
            )
    }
    fn terms(&self, cx: &Context<Self>) -> Div {
        card()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_3()
            .child(rim())
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_lg()
                    .child(self.t(TextKey::TermsLicense)),
            )
            .child(
                div()
                    .id("eula-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_left()
                    .p_3()
                    .bg(theme::rgb(theme::BG_PRIMARY))
                    .rounded(px(10.))
                    .child(release::LICENSE),
            )
            .child(
                button(
                    "accept-eula",
                    format!(
                        "{} {}",
                        if self.accepted { "☑" } else { "☐" },
                        self.t(TextKey::AcceptTerms)
                    ),
                    theme::ACCENT_EMERALD,
                    self.accepted,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.accepted = !view.accepted;
                    cx.notify();
                })),
            )
    }
    fn install(&self, cx: &Context<Self>) -> Div {
        let complete = self.result.as_ref().is_some_and(Result::is_ok);
        let fraction = if complete {
            1.0
        } else {
            self.progress
                .as_ref()
                .map_or(0., |p| p.completed as f32 / p.total as f32)
        };
        let mut panel = card()
            .flex_1()
            .p_4()
            .gap_3()
            .child(rim())
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child(self.t(TextKey::InstallPage)),
            )
            .child(div().text_xs().child(self.t(TextKey::InstallDirectory)))
            .child(
                div()
                    .border_1()
                    .rounded(px(8.))
                    .border_color(theme::rgb(if self.editing {
                        theme::ACCENT_CYAN
                    } else {
                        theme::BORDER_SUBTLE
                    }))
                    .bg(theme::rgb(theme::BG_PRIMARY))
                    .p_2()
                    .text_left()
                    .font_family(theme::FONT_MONO)
                    .when(self.editing && self.select_all, |d| {
                        d.bg(theme::alpha(theme::ACCENT_VIOLET, 0x55))
                    })
                    .child(format!(
                        "{}{}",
                        self.target,
                        if self.editing { "│" } else { "" }
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _: &MouseDownEvent, window, cx| {
                            if !view.busy && !view.result.as_ref().is_some_and(Result::is_ok) {
                                view.editing = true;
                                window.focus(&view.focus);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .when(!self.busy && !complete, |panel| panel.child(
                button("browse-install-directory", self.t(TextKey::BrowseFolder), theme::ACCENT_CYAN, false)
                    .on_click(cx.listener(|view, _, _, cx| view.browse(cx)))
            ))
            .child(release_ui::progress_bar(fraction, theme::ACCENT_EMERALD))
            .child(
                dir_row(self.language.is_rtl())
                    .justify_between()
                    .child(if complete {
                        self.t(TextKey::InstallComplete)
                    } else if self.busy {
                        self.t(TextKey::Installing)
                    } else {
                        self.t(TextKey::InstallReady)
                    })
                    .child(format!("{}%", (fraction * 100.) as u32)),
            );
        if let Some(progress) = &self.progress {
            let key = match progress.message.as_str() {
                "Documentation" => TextKey::Documentation,
                "Shortcut" => TextKey::CreatingShortcuts,
                "Registry" => TextKey::RegisteringUninstall,
                _ => TextKey::CopyingPayload,
            };
            panel = panel.child(div().text_xs().child(self.t(key)));
        }
        if let Some(Err(error)) = &self.result {
            panel = panel.child(
                div()
                    .text_color(theme::rgb(theme::ACCENT_ROSE))
                    .child(self.t(TextKey::InstallFailed))
                    .child(error.clone()),
            );
        }
        if complete {
            panel = panel.child(
                dir_row(self.language.is_rtl())
                    .gap_2()
                    .child(
                        button(
                            "launch-installed",
                            self.t(TextKey::LaunchIde),
                            theme::ACCENT_EMERALD,
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Err(e) = release::launch_ide(&PathBuf::from(view.target.trim()))
                            {
                                view.result = Some(Err(e.to_string()));
                                cx.notify();
                            } else {
                                cx.quit();
                            }
                        })),
                    )
                    .child(
                        button(
                            "finish-close",
                            self.t(TextKey::Close),
                            theme::ACCENT_CYAN,
                            false,
                        )
                        .on_click(|_, _, cx| cx.quit()),
                    ),
            );
        }
        panel
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rtl = self.language.is_rtl();
        let tabs = [
            (Page::Welcome, TextKey::Welcome),
            (Page::Comparison, TextKey::WhyIde),
            (Page::Terms, TextKey::TermsLicense),
            (Page::Install, TextKey::InstallPage),
        ]
        .into_iter()
        .map(|(page, key)| {
            badge(
                self.t(key),
                if self.page == page {
                    theme::ACCENT_CYAN
                } else {
                    theme::TEXT_MUTED
                },
            )
        });
        let page = match self.page {
            Page::Welcome => self.welcome(),
            Page::Comparison => self.comparison(),
            Page::Terms => self.terms(cx),
            Page::Install => self.install(cx),
        };
        let can_next = self.page != Page::Install && (self.page != Page::Terms || self.accepted);
        release_ui::shell(self.language)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(release_ui::titlebar(
                "R&A Setup",
                self.language,
                self.busy,
                cx.listener(|_, _, window, cx| {
                    if let Some(mode) = ra_binary_ide::ui::window_chrome::theme_choice(theme::mode()) { theme::set_mode(mode); }
                    window.refresh();
                    cx.notify();
                }),
                cx.listener(|view, _, _, cx| {
                    if let Some(language) = ra_binary_ide::ui::window_chrome::language_choice(view.language) { view.language = language; }
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_3()
                    .child(dir_row(rtl).gap_2().children(tabs))
                    .child(page)
                    .child(
                        dir_row(rtl)
                            .justify_between()
                            .child(
                                button(
                                    "setup-back",
                                    self.t(TextKey::PreviousPage),
                                    theme::ACCENT_CYAN,
                                    false,
                                )
                                .when(self.page == Page::Welcome || self.busy, |b| b.opacity(0.4))
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.previous();
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.page == Page::Install && !self.busy && !self.result.as_ref().is_some_and(Result::is_ok), |row| {
                                row.child(button("install-start", self.t(TextKey::InstallPage), theme::ACCENT_EMERALD, true)
                                    .on_click(cx.listener(|view, _, _, cx| { view.start(cx); cx.notify(); })))
                            })
                            .when(self.page != Page::Install, |row| {
                                row.child(
                                    button(
                                        "setup-next",
                                        self.t(TextKey::NextPage),
                                        theme::ACCENT_CYAN,
                                        can_next,
                                    )
                                    .when(!can_next, |b| b.opacity(0.4))
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.next();
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    ),
            )
    }
}

fn main() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(name) = exe.file_name() {
            if name.eq_ignore_ascii_case(release::IDE_EXE) {
                ra_binary_ide::app::run();
                return;
            }
            if name.eq_ignore_ascii_case(release::UNINSTALL_EXE) {
                release::uninstall_ui::run();
                return;
            }
        }
    }
    release_ui::run_window("R&A Binary IDE Setup", 800., 680., Setup::new);
}
