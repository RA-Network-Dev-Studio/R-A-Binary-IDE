//! Top navigation and execution control bar.

use gpui::{div, prelude::*, px, Context, Entity, Window};

use crate::i18n::{self, Language, TextKey};
use crate::state::{ExecutionStatus, IdeState, ShortcutAction, ShortcutMap, SPEEDS};
use crate::theme::{self, rgb};
use crate::ui::{button, dir_row, field, hint, on_state_click};

pub struct Toolbar {
    state: Entity<IdeState>,
}

impl Toolbar {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }

    fn execution_controls(
        &self,
        can_step_back: bool,
        language: Language,
        shortcuts: &ShortcutMap,
    ) -> impl IntoElement {
        let state = &self.state;
        let t = |key| i18n::display_text(language, key);
        let tip = |key, action| format!("{} ({})", t(key), shortcuts.key(action));
        let label = |icon: &str, key| format!("{icon} {}", i18n::display_text(language, key));
        let back_color = if can_step_back {
            theme::ACCENT_CYAN
        } else {
            theme::TEXT_MUTED
        };
        dir_row(language.is_rtl())
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                button(
                    "run",
                    label("▶", TextKey::Run),
                    theme::ACCENT_EMERALD,
                    false,
                )
                .tooltip(hint(tip(TextKey::Run, ShortcutAction::Run)))
                .on_click(on_state_click(state, IdeState::run)),
            )
            .child(
                button(
                    "pause",
                    label("⏸", TextKey::Pause),
                    theme::ACCENT_AMBER,
                    false,
                )
                .tooltip(hint(tip(TextKey::Pause, ShortcutAction::Run)))
                .on_click(on_state_click(state, IdeState::pause)),
            )
            .child(
                button(
                    "step",
                    label("⏭", TextKey::StepForward),
                    theme::ACCENT_CYAN,
                    false,
                )
                .tooltip(hint(tip(TextKey::StepForward, ShortcutAction::Step)))
                .on_click(on_state_click(state, IdeState::step)),
            )
            .child(
                button(
                    "step-back",
                    label("⏮", TextKey::StepBack),
                    back_color,
                    false,
                )
                .tooltip(hint(tip(TextKey::StepBack, ShortcutAction::Back)))
                .when(!can_step_back, |b| b.opacity(0.4).cursor_default())
                .on_click(on_state_click(state, IdeState::step_back)),
            )
            .child(
                button(
                    "reset",
                    label("↺", TextKey::Reset),
                    theme::ACCENT_ROSE,
                    false,
                )
                .tooltip(hint(tip(TextKey::Reset, ShortcutAction::Reset)))
                .on_click(on_state_click(state, IdeState::reset)),
            )
    }
}

impl Toolbar {
    fn action_bar(
        &self,
        snippets_open: bool,
        export_dir: String,
        language: Language,
        release_building: bool,
    ) -> impl IntoElement {
        let state = &self.state;
        let rtl = language.is_rtl();
        let t = |key| i18n::display_text(language, key);
        dir_row(rtl)
            .flex_none()
            .items_center()
            .gap_1()
            .w_full()
            .h(px(theme::ACTION_BAR_HEIGHT))
            .px_3()
            .bg(rgb(theme::BG_SECONDARY))
            .border_b_1()
            .border_color(theme::border())
            .child(
                button(
                    "snippets",
                    t(TextKey::InjectBlock),
                    theme::ACCENT_VIOLET,
                    snippets_open,
                )
                .tooltip(hint(t(TextKey::TipSnippets)))
                .on_click(on_state_click(state, IdeState::toggle_snippets)),
            )
            .child(div().w(px(12.0)))
            .child(
                button("save", t(TextKey::Save), theme::ACCENT_BLUE, false)
                    .tooltip(hint(t(TextKey::TipSave)))
                    .on_click(on_state_click(state, IdeState::save_workspace)),
            )
            .child(
                button("load", t(TextKey::Load), theme::ACCENT_BLUE, false)
                    .tooltip(hint(t(TextKey::TipLoad)))
                    .on_click(on_state_click(state, IdeState::load_workspace)),
            )
            .child(div().w(px(12.0)))
            .child(
                button(
                    "export-bin",
                    t(TextKey::ExportBin),
                    theme::ACCENT_CYAN,
                    false,
                )
                .tooltip(hint(t(TextKey::TipExportBin)))
                .on_click(on_state_click(state, IdeState::export_bin)),
            )
            .child(
                button(
                    "build-exe",
                    t(TextKey::BuildExe),
                    theme::ACCENT_EMERALD,
                    false,
                )
                .tooltip(hint(t(TextKey::TipBuildExe)))
                .on_click(on_state_click(state, IdeState::build_exe)),
            )
            .child(
                button(
                    "build-release",
                    t(if release_building {
                        TextKey::ReleaseBuilding
                    } else {
                        TextKey::BuildReleaseSuite
                    }),
                    theme::ACCENT_VIOLET,
                    release_building,
                )
                .tooltip(hint(t(TextKey::BuildReleaseSuite)))
                .on_click(on_state_click(state, IdeState::build_release_suite)),
            )
            .child(
                // The path itself stays left to right beside its label.
                field(rtl, t(TextKey::Files), export_dir)
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED)),
            )
    }
}

fn status_color(status: ExecutionStatus) -> u32 {
    match status {
        ExecutionStatus::Idle => theme::TEXT_MUTED,
        ExecutionStatus::Running => theme::ACCENT_EMERALD,
        ExecutionStatus::WaitingForInput => theme::ACCENT_CYAN,
        ExecutionStatus::Paused => theme::ACCENT_AMBER,
        ExecutionStatus::Halted => theme::ACCENT_ORANGE,
        ExecutionStatus::Error => theme::ACCENT_ROSE,
    }
}

impl Render for Toolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let status = state.status;
        let speed = state.execution_speed_ms;
        let template = state.selected_template;
        let color = status_color(status);
        let can_step_back = state.can_step_back();
        let snippets_open = state.snippets_open;
        let export_dir = state.export_dir.display().to_string();
        let language = state.language;
        let rtl = language.is_rtl();

        let speeds = SPEEDS.iter().enumerate().map(|(index, &(label, delay))| {
            button(("speed", index), label, theme::ACCENT_CYAN, speed == delay).on_click(
                on_state_click(&self.state, move |state| state.set_speed(delay)),
            )
        });

        let main_bar = dir_row(rtl)
            .flex_none()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(theme::TOOLBAR_HEIGHT))
            .px_3()
            .gap_2()
            .bg(rgb(theme::BG_TERTIARY))
            .border_b_1()
            .border_color(theme::border())
            .child(self.execution_controls(can_step_back, language, &state.shortcuts))
            .child(
                dir_row(rtl)
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(dir_row(rtl).gap_1().children(speeds))
                    .child(
                        button(
                            "template",
                            format!(
                                "{}: {} ▾",
                                i18n::display_text(language, TextKey::Templates),
                                i18n::display_text(language, template.text_key())
                            ),
                            theme::ACCENT_ORANGE,
                            false,
                        )
                        .min_w(px(140.0))
                        .on_click(on_state_click(&self.state, IdeState::cycle_template)),
                    )
                    .child(
                        dir_row(rtl)
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .min_w(px(148.0))
                            .px_2()
                            .whitespace_nowrap()
                            .h(px(26.0))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::alpha(color, 0x66))
                            .bg(theme::alpha(color, 0x14))
                            .text_xs()
                            .text_color(rgb(color))
                            .child(div().size(px(8.0)).rounded_full().bg(rgb(color)))
                            .child(i18n::display_text(language, status.text_key())),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(main_bar)
            .child(self.action_bar(
                snippets_open,
                export_dir,
                language,
                state.release_build.pending(),
            ))
    }
}
