//! Built-in console / log output panel.

use std::time::Duration;

use gpui::{
    div, prelude::*, px, App, Context, Div, Entity, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ScrollHandle, Window,
};

use crate::console::{AnsiColor, AnsiStyle, StyledSegment};
use crate::i18n::TextKey;
use crate::state::{ExecutionStatus, IdeState, PanelTab};
use crate::theme::{self, rgb};
use crate::ui::{button, card, dir_row, on_state_click, rim};

const PROMPT: &str = "bin64@vm:~$ ";
const CURSOR_BLINK: Duration = Duration::from_millis(530);

pub struct ConsolePane {
    state: Entity<IdeState>,
    scroll: ScrollHandle,
    cursor_visible: bool,
    focus: FocusHandle,
    /// (waiting, expanded) at the last render: focus moves on a change only.
    seen: (bool, bool),
}

impl Focusable for ConsolePane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ConsolePane {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |pane, _, cx| {
            pane.scroll.scroll_to_bottom();
            cx.notify();
        })
        .detach();

        // Blink on a timer so an idle window is not redrawn every frame.
        cx.spawn(async move |pane, cx| loop {
            cx.background_executor().timer(CURSOR_BLINK).await;
            let alive = pane.update(cx, |pane, cx| {
                pane.cursor_visible = !pane.cursor_visible;
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();

        Self {
            state,
            scroll: ScrollHandle::new(),
            cursor_visible: true,
            focus: cx.focus_handle(),
            seen: (false, false),
        }
    }

    fn update_state(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut IdeState)) {
        self.state.update(cx, |state, cx| {
            action(state);
            cx.notify();
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();

        if modifiers.control && key == "c" {
            self.update_state(cx, IdeState::abort);
        } else if modifiers.secondary() && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.update_state(cx, |state| state.paste_input(&text));
            }
        } else if modifiers.control || modifiers.platform {
            // Leave other shortcuts to the application and the system.
            return;
        } else {
            match key {
                "enter" => self.update_state(cx, IdeState::submit_input),
                "backspace" => self.update_state(cx, IdeState::backspace_input),
                "space" => self.update_state(cx, |state| state.type_char(' ')),
                "tab" => self.update_state(cx, |state| state.type_char('\t')),
                "escape" => self.update_state(cx, IdeState::escape),
                _ => {
                    let Some(typed) = keystroke.key_char.clone() else {
                        return;
                    };
                    self.update_state(cx, |state| typed.chars().for_each(|c| state.type_char(c)));
                }
            }
        }
        cx.stop_propagation();
    }

    fn cursor(&self, focused: bool) -> Div {
        div()
            .flex_none()
            .w(px(7.0))
            .h(px(14.0))
            .bg(rgb(if focused {
                theme::ACCENT_CYAN
            } else {
                theme::TEXT_MUTED
            }))
            .opacity(if self.cursor_visible { 1.0 } else { 0.0 })
    }
}

fn style_color(style: AnsiStyle) -> u32 {
    let Some(color) = style.color else {
        return theme::TEXT_PRIMARY;
    };
    let (normal, index) = match color {
        AnsiColor::Black => (theme::BIT_ZERO, 0),
        AnsiColor::Red => (theme::ACCENT_ROSE, 1),
        AnsiColor::Green => (theme::ACCENT_EMERALD, 2),
        AnsiColor::Yellow => (theme::ACCENT_AMBER, 3),
        AnsiColor::Blue => (theme::ACCENT_BLUE, 4),
        AnsiColor::Magenta => (theme::ACCENT_VIOLET, 5),
        AnsiColor::Cyan => (theme::ACCENT_CYAN, 6),
        AnsiColor::White => (theme::TEXT_PRIMARY, 7),
    };
    if style.bright {
        theme::ANSI_BRIGHT[index]
    } else {
        normal
    }
}

fn row() -> Div {
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .min_h(px(18.0))
}

fn styled_row(segments: &[StyledSegment]) -> Div {
    row().children(segments.iter().map(|segment| {
        div()
            .text_color(rgb(style_color(segment.style)))
            .when(segment.style.bold, |span| span.font_weight(FontWeight::BOLD))
            .child(segment.text.clone())
    }))
}

impl Render for ConsolePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let tab = state.active_panel_tab;
        let vram_open = state.vram_window_open;
        let expanded = state.console_expanded;
        let gpu_active = state.cpu.gpu.vram_write_count > 0;
        let waiting = state.status == ExecutionStatus::WaitingForInput;
        let accepting = state.accepts_input();
        let typed = state.input.text().to_string();
        let language = state.language;
        let rtl = language.is_rtl();
        let t = |key| crate::i18n::display_text(language, key);
        // The program's prompt is unfinished, so typing continues on its line.
        let inline = accepting && state.terminal.is_open();
        let lines: Vec<Vec<StyledSegment>> = match tab {
            PanelTab::ConsoleOutput => state
                .terminal
                .lines()
                .iter()
                .map(|line| line.segments.clone())
                .collect(),
            PanelTab::SystemLogs => state
                .active_lines()
                .iter()
                .map(|line| {
                    vec![StyledSegment {
                        text: line.clone(),
                        style: AnsiStyle::default(),
                    }]
                })
                .collect(),
        };

        if (waiting && !self.seen.0) || (expanded && !self.seen.1) {
            window.focus(&self.focus);
        }
        self.seen = (waiting, expanded);
        let focused = self.focus.is_focused(window);

        let header = dir_row(rtl)
            .flex_none()
            .when(!expanded, |header| header.rounded_t(px(theme::INNER_RADIUS)))
            .items_center()
            .justify_between()
            .h(px(34.0))
            .px_3()
            .bg(rgb(theme::BG_TERTIARY))
            .border_b_1()
            .border_color(theme::border())
            .child(
                dir_row(rtl)
                    .gap_1()
                    .child(
                        button(
                            "tab-output",
                            t(TextKey::TerminalOutput),
                            theme::ACCENT_CYAN,
                            tab == PanelTab::ConsoleOutput,
                        )
                        .on_click(on_state_click(&self.state, |state| {
                            state.select_tab(PanelTab::ConsoleOutput)
                        })),
                    )
                    .child(
                        button(
                            "tab-logs",
                            t(TextKey::SystemLog),
                            theme::ACCENT_CYAN,
                            tab == PanelTab::SystemLogs,
                        )
                        .on_click(on_state_click(&self.state, |state| {
                            state.select_tab(PanelTab::SystemLogs)
                        })),
                    ),
            )
            .child(
                dir_row(rtl)
                    .gap_1()
                    .child(
                        button(
                            "expand",
                            t(if expanded { TextKey::Dock } else { TextKey::PopOut }),
                            theme::ACCENT_VIOLET,
                            expanded,
                        )
                        .on_click(on_state_click(&self.state, IdeState::toggle_console_expanded)),
                    )
                    .when(gpu_active, |buttons| {
                        buttons.child(
                            button(
                                "gpu-pill",
                                format!("● {}", t(TextKey::GpuScreen)),
                                theme::ACCENT_EMERALD,
                                vram_open,
                            )
                                .on_click(on_state_click(&self.state, IdeState::toggle_vram)),
                        )
                    })
                    .child(
                        button("vram", t(TextKey::VramView), theme::ACCENT_ORANGE, vram_open)
                            .on_click(on_state_click(&self.state, IdeState::toggle_vram)),
                    )
                    .child(
                        button("clear", t(TextKey::Clear), theme::ACCENT_ROSE, false)
                            .on_click(on_state_click(&self.state, IdeState::clear_console)),
                    ),
            );

        let title_bar = dir_row(rtl)
            .flex_none()
            .rounded_t(px(theme::INNER_RADIUS))
            .items_center()
            .justify_between()
            .h(px(36.0))
            .px_3()
            .bg(theme::alpha(theme::ACCENT_VIOLET, 0x1F))
            .border_b_1()
            .border_color(theme::glass_border())
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(t(TextKey::LiveTerminal)),
            )
            .child(
                button(
                    "close-cmd",
                    format!("✕ {}", t(TextKey::Close)),
                    theme::ACCENT_ROSE,
                    false,
                )
                    .on_click(on_state_click(&self.state, IdeState::toggle_console_expanded)),
            );

        let banner = div()
            .flex_none()
            .px_3()
            .py_1()
            .bg(theme::alpha(theme::ACCENT_CYAN, 0x1F))
            .text_color(rgb(theme::ACCENT_CYAN))
            .when(rtl, |banner| banner.text_right())
            .child(t(TextKey::StdinBanner));

        let count = lines.len();
        let mut rows: Vec<Div> = Vec::with_capacity(count + 1);
        for (index, segments) in lines.iter().enumerate() {
            let mut line = styled_row(segments);
            if inline && tab == PanelTab::ConsoleOutput && index + 1 == count {
                line = line.child(typed.clone()).child(self.cursor(focused));
            }
            rows.push(line);
        }
        if tab == PanelTab::ConsoleOutput && !inline {
            let prompt = if accepting { "> " } else { PROMPT };
            rows.push(
                row()
                    .child(div().text_color(rgb(theme::ACCENT_EMERALD)).child(prompt))
                    .when(accepting, |line| line.child(typed.clone()))
                    .child(self.cursor(focused)),
            );
        }

        let terminal = div()
            .id("terminal")
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .py_2()
            // Terminal output is always left to right.
            .text_left()
            .overflow_y_scroll()
            .children(rows);

        card()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|pane, _: &MouseDownEvent, window, cx| {
                    window.focus(&pane.focus);
                    cx.notify();
                }),
            )
            .flex_none()
            .w_full()
            .map(|pane| {
                if expanded {
                    pane.h_full()
                        .overflow_hidden()
                        .bg(gpui::rgba(theme::tokens().overlay))
                } else {
                    pane.h(px(theme::CONSOLE_HEIGHT))
                        .bg(rgb(theme::BG_TERMINAL))
                }
            })
            .border_color(if focused {
                theme::alpha(theme::ACCENT_CYAN, 0x80)
            } else {
                theme::glass_border()
            })
            .font_family(theme::FONT_MONO)
            .text_xs()
            .when(expanded, |pane| pane.child(title_bar))
            .child(header)
            .when(waiting, |pane| pane.child(banner))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(terminal),
            )
            .child(rim())
    }
}
