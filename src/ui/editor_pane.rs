//! Interactive binary code editor. All editing rules live in
//! `editor::document`; this view maps input to it and draws the result.

use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, App, BoxShadow, Context, Div, Entity, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ScrollHandle, Stateful, Task, Window,
};

use crate::cpu::disassemble_line;
use crate::editor::document::BYTE_BITS;
use crate::editor::{BinaryDocument, BinaryLine, EditorValidationError, LineStatus, ParsedLine};
use crate::i18n::{self, Language, TextKey};
use crate::state::IdeState;
use crate::theme::{self, rgb};
use crate::ui::{badge, card, dir_row, field, rim};

const GLOW_BAR_WIDTH: f32 = 3.0;
const BREAKPOINT_WIDTH: f32 = 20.0;
const ADDRESS_WIDTH: f32 = 52.0;
const NUMBER_WIDTH: f32 = 28.0;
const HEX_WIDTH: f32 = 150.0;
const DISASM_WIDTH: f32 = 230.0;
const WARNING_DURATION: Duration = Duration::from_millis(2500);

pub struct EditorPane {
    state: Entity<IdeState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// (cursor line, execution line) last scrolled to, so that unrelated
    /// updates do not undo manual scrolling.
    followed: (usize, Option<usize>),
    seen_warning: u64,
    /// Dropping the task cancels a pending dismissal.
    warning_timer: Option<Task<()>>,
}

impl Focusable for EditorPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorPane {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |pane, state, cx| {
            let state = state.read(cx);
            let cursor = state.document.cursor_line();
            let executing = state.document.active_exec_line;
            let generation = state.warning_generation;

            if executing != pane.followed.1 {
                if let Some(line) = executing {
                    pane.scroll.scroll_to_item(line);
                }
            } else if cursor != pane.followed.0 {
                pane.scroll.scroll_to_item(cursor);
            }
            pane.followed = (cursor, executing);

            if generation != pane.seen_warning {
                pane.seen_warning = generation;
                pane.dismiss_later(generation, cx);
            }
            cx.notify();
        })
        .detach();

        Self {
            state,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            followed: (0, None),
            seen_warning: 0,
            warning_timer: None,
        }
    }

    fn dismiss_later(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.warning_timer = Some(cx.spawn(async move |pane, cx| {
            cx.background_executor().timer(WARNING_DURATION).await;
            // An error means the pane is gone, so there is nothing to clear.
            let _ = pane.update(cx, |pane, cx| {
                pane.state.update(cx, |state, cx| {
                    if state.dismiss_warning(generation) {
                        cx.notify();
                    }
                });
            });
        }));
    }

    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut BinaryDocument) -> Result<(), EditorValidationError>,
    ) {
        self.state.update(cx, |state, cx| {
            state.edit(action);
            cx.notify();
        });
    }

    /// Cursor and breakpoint changes, which leave the program itself alone.
    fn navigate(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut BinaryDocument)) {
        self.state.update(cx, |state, cx| {
            action(&mut state.document);
            cx.notify();
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;

        if modifiers.secondary() && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.edit(cx, |doc| doc.paste(&text));
            }
            cx.stop_propagation();
            return;
        }
        // Leave other shortcuts to the application and the system.
        if modifiers.control || modifiers.platform {
            return;
        }

        match keystroke.key.as_str() {
            "backspace" => self.edit(cx, |doc| {
                doc.backspace();
                Ok(())
            }),
            "delete" => self.edit(cx, |doc| {
                doc.delete();
                Ok(())
            }),
            "enter" => self.edit(cx, |doc| {
                doc.enter();
                Ok(())
            }),
            "up" => self.navigate(cx, BinaryDocument::move_up),
            "down" => self.navigate(cx, BinaryDocument::move_down),
            "left" => self.navigate(cx, BinaryDocument::move_left),
            "right" => self.navigate(cx, BinaryDocument::move_right),
            "home" => self.navigate(cx, BinaryDocument::move_home),
            "end" => self.navigate(cx, BinaryDocument::move_end),
            "tab" | "escape" | "space" => return,
            _ => {
                // Keys that type nothing (F1, Page Up, ...) have no key_char.
                let Some(typed) = keystroke.key_char.as_ref().and_then(|s| s.chars().next()) else {
                    return;
                };
                self.edit(cx, |doc| doc.insert_char(typed));
            }
        }
        cx.stop_propagation();
    }

    /// A clickable position in front of the bit at `column`.
    fn bit_cell(
        &self,
        line: usize,
        column: usize,
        caret: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_none()
            .w(px(10.0))
            .h(px(18.0))
            .border_l_2()
            .border_color(theme::alpha(
                theme::TEXT_PRIMARY,
                if caret == Some(column) { 0xFF } else { 0x00 },
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |pane, _: &MouseDownEvent, window, cx| {
                    window.focus(&pane.focus);
                    pane.navigate(cx, |doc| doc.set_cursor(line, column));
                    cx.stop_propagation();
                }),
            )
    }

    fn bit_column(
        &self,
        index: usize,
        line: &BinaryLine,
        status: LineStatus,
        caret: Option<usize>,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Div {
        let length = line.bits().len();
        let mut groups: Vec<Div> = Vec::new();

        for (byte_index, chunk) in line.bits().as_bytes().chunks(BYTE_BITS).enumerate() {
            let mut group = div()
                .flex()
                .flex_none()
                .rounded_sm()
                // The first byte is accented to mark where the instruction starts.
                .when(byte_index == 0, |group| {
                    group
                        .bg(theme::alpha(theme::ACCENT_CYAN, 0x18))
                        .font_weight(FontWeight::BOLD)
                });
            for (bit_index, &bit) in chunk.iter().enumerate() {
                let column = byte_index * BYTE_BITS + bit_index;
                let color = if bit == b'1' {
                    theme::ACCENT_CYAN
                } else {
                    theme::BIT_ZERO
                };
                group = group.child(
                    self.bit_cell(index, column, caret, cx)
                        .text_color(rgb(color))
                        .child(if bit == b'1' { "1" } else { "0" }),
                );
            }
            groups.push(group);
        }

        // The position after the last bit stays attached to a partial byte and
        // otherwise sits where the next byte will start.
        let end = self.bit_cell(index, length, caret, cx);
        match groups.pop() {
            Some(last) if length % BYTE_BITS != 0 => groups.push(last.child(end)),
            Some(last) => {
                groups.push(last);
                groups.push(div().flex().child(end));
            }
            None => groups.push(div().flex().child(end)),
        }

        let column = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .items_center()
            .min_w_0()
            .gap_x(px(8.0))
            .px_2()
            .children(groups);

        match status {
            LineStatus::IncompleteByte { missing_bits } => column.child(badge(
                format!("-{missing_bits} {}", i18n::display_text(language, TextKey::Bit)),
                theme::ACCENT_AMBER,
            )),
            LineStatus::Empty | LineStatus::Complete => column,
        }
    }

    fn gutter(
        &self,
        index: usize,
        offset: usize,
        is_cursor_line: bool,
        is_executing: bool,
        has_breakpoint: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let dot = div()
            .size(px(10.0))
            .rounded_full()
            .when(has_breakpoint, |dot| {
                dot.bg(rgb(theme::ACCENT_ROSE))
                    .shadow(glow(theme::ACCENT_ROSE))
            });

        let breakpoint_area = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(BREAKPOINT_WIDTH))
            .h(px(22.0))
            .cursor_pointer()
            .hover(|style| style.bg(theme::alpha(theme::ACCENT_ROSE, 0x30)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |pane, _: &MouseDownEvent, window, cx| {
                    window.focus(&pane.focus);
                    pane.navigate(cx, |doc| doc.toggle_breakpoint(index));
                    cx.stop_propagation();
                }),
            )
            .child(dot);

        let address_color = if is_executing {
            theme::ACCENT_EMERALD
        } else if is_cursor_line {
            theme::ACCENT_CYAN
        } else {
            theme::TEXT_MUTED
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .child(
                div()
                    .w(px(GLOW_BAR_WIDTH))
                    .h(px(22.0))
                    .when(is_executing, |bar| {
                        bar.bg(rgb(theme::ACCENT_EMERALD))
                            .shadow(glow(theme::ACCENT_EMERALD))
                    }),
            )
            .child(breakpoint_area)
            .child(
                div()
                    .w(px(ADDRESS_WIDTH))
                    .text_color(rgb(address_color))
                    .child(format!("0x{offset:04X}")),
            )
            .child(
                div()
                    .w(px(NUMBER_WIDTH))
                    .text_color(theme::alpha(theme::TEXT_MUTED, 0x90))
                    .child(format!("{}", index + 1)),
            )
    }

    fn code_row(
        &self,
        index: usize,
        line: &BinaryLine,
        parsed: &ParsedLine,
        document: &BinaryDocument,
        focused: bool,
        language: Language,
        column_widths: (f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_cursor_line = document.cursor_line() == index;
        let is_executing = document.active_exec_line == Some(index);
        let caret = (focused && is_cursor_line).then(|| document.cursor_bit_col());

        div()
            .id(("code-line", index))
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .min_h(px(26.0))
            .cursor_text()
            .when(is_cursor_line, |row| {
                row.bg(theme::alpha(theme::TEXT_PRIMARY, 0x0C))
            })
            .when(is_executing, |row| {
                row.bg(theme::alpha(theme::ACCENT_EMERALD, 0x1F))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |pane, _: &MouseDownEvent, window, cx| {
                    window.focus(&pane.focus);
                    pane.navigate(cx, |doc| {
                        let column = doc.cursor_bit_col();
                        doc.set_cursor(index, column);
                    });
                    cx.stop_propagation();
                }),
            )
            .child(self.gutter(
                index,
                parsed.offset_bytes,
                is_cursor_line,
                is_executing,
                document.has_breakpoint(index),
                cx,
            ))
            .child(self.bit_column(index, line, parsed.status, caret, language, cx))
            .child(hex_column(parsed, language, column_widths.0))
            .child(disassembly_column(parsed, column_widths.1))
    }
}

fn glow(color: u32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme::alpha(color, theme::tokens().shadow_alpha).into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(8.0),
        spread_radius: px(1.0),
    }]
}

fn hex_column(parsed: &ParsedLine, language: Language, width: f32) -> Div {
    let column = div().flex_none().w(px(width)).px_2().overflow_hidden();
    match parsed.status {
        LineStatus::IncompleteByte { missing_bits } => column.flex().child(badge(
            format!(
                "{}: {missing_bits}",
                i18n::display_text(language, TextKey::MissingBits)
            ),
            theme::ACCENT_AMBER,
        )),
        LineStatus::Empty | LineStatus::Complete => column
            .text_color(rgb(theme::ACCENT_ORANGE))
            .child(parsed.hex()),
    }
}

/// Decoded live from the line's complete bytes on every render.
fn disassembly_column(parsed: &ParsedLine, width: f32) -> Div {
    let text = disassemble_line(&parsed.bytes, parsed.offset_bytes as u64);
    let color = if text.starts_with("db ") {
        theme::alpha(theme::TEXT_MUTED, 0xC0)
    } else {
        theme::alpha(theme::TEXT_PRIMARY, 0xE0)
    };
    div()
        .flex_none()
        .w(px(width))
        .px_2()
        .truncate()
        .text_color(color)
        .child(text)
}

fn status_bar(
    document: &BinaryDocument,
    parsed: &[ParsedLine],
    warning: Option<String>,
    language: Language,
) -> Div {
    let rtl = language.is_rtl();
    let t = |key| i18n::display_text(language, key);
    let valid = parsed
        .iter()
        .filter(|line| line.status == LineStatus::Complete)
        .count();
    let incomplete = parsed
        .iter()
        .filter(|line| matches!(line.status, LineStatus::IncompleteByte { .. }))
        .count();
    let total_bytes = document.complete_program().len();

    let metrics = dir_row(rtl)
        .flex_none()
        .items_center()
        .gap_3()
        .h(px(24.0))
        .px_3()
        .text_color(rgb(theme::TEXT_MUTED))
        .child(field(
            rtl,
            t(TextKey::Line),
            (document.cursor_line() + 1).to_string(),
        ))
        .child(field(
            rtl,
            t(TextKey::Bit),
            (document.cursor_bit_col() + 1).to_string(),
        ))
        .child(field(rtl, t(TextKey::TotalBytes), total_bytes.to_string()))
        .child(field(rtl, t(TextKey::Valid), valid.to_string()))
        .child(field(rtl, t(TextKey::Incomplete), incomplete.to_string()));

    div()
        .flex()
        .flex_col()
        .flex_none()
        .bg(rgb(theme::BG_TERTIARY))
        .rounded_b(px(theme::INNER_RADIUS))
        .border_t_1()
        .border_color(theme::border())
        .text_xs()
        // Its own row, so the message is readable at the minimum window width.
        .when_some(warning, |bar, message| {
            bar.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(theme::alpha(theme::ACCENT_AMBER, 0x24))
                    .text_color(rgb(theme::ACCENT_AMBER))
                    .child(message),
            )
        })
        .child(metrics)
}

impl Render for EditorPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        // Cloned so that rows can register listeners through `cx`.
        let state = self.state.read(cx);
        let document = state.document.clone();
        let tab_title = state
            .workspace
            .active
            .as_deref()
            .map_or("main.bin", |path| path.rsplit('/').next().unwrap_or(path))
            .to_string();
        let warning = state.editor_warning.clone();
        let parsed = document.parsed_lines();
        let language = state.language;
        let column_widths = if state.python_translator_open {
            (100.0, 150.0)
        } else {
            (HEX_WIDTH, DISASM_WIDTH)
        };
        let rtl = language.is_rtl();
        let t = |key| i18n::display_text(language, key);

        let tab_bar = dir_row(rtl)
            .flex_none()
            .rounded_t(px(theme::INNER_RADIUS))
            .items_center()
            .justify_between()
            .h(px(34.0))
            .px_3()
            .bg(rgb(theme::BG_SECONDARY))
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .px_4()
                    .bg(rgb(theme::BG_PRIMARY))
                    .border_r_1()
                    .border_t_2()
                    .border_color(rgb(if focused {
                        theme::ACCENT_CYAN
                    } else {
                        theme::BORDER_SUBTLE
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tab_title),
            )
            .child(badge(t(TextKey::RawBinary), theme::ACCENT_EMERALD));

        let gutter_width = GLOW_BAR_WIDTH + BREAKPOINT_WIDTH + ADDRESS_WIDTH + NUMBER_WIDTH;
        let column_header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.0))
            .bg(rgb(theme::BG_TERTIARY))
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
            .child(
                div()
                    .flex_none()
                    .w(px(gutter_width))
                    .pl(px(GLOW_BAR_WIDTH))
                    .truncate()
                    .when(rtl, |cell| cell.text_right())
                    .child(t(TextKey::Address)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .when(rtl, |cell| cell.text_right())
                    .child(t(TextKey::Binary)),
            )
            .child(div().flex_none().w(px(column_widths.0)).px_2().child("HEX"))
            .child(
                div()
                    .flex_none()
                    .w(px(column_widths.1))
                    .px_2()
                    .when(rtl, |cell| cell.text_right())
                    .child(t(TextKey::Disassembly)),
            );

        let mut rows = Vec::with_capacity(parsed.len());
        for (index, (line, parsed_line)) in document.lines().iter().zip(&parsed).enumerate() {
            rows.push(self.code_row(
                index,
                line,
                parsed_line,
                &document,
                focused,
                language,
                column_widths,
                cx,
            ));
        }

        card()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(theme::BG_PRIMARY))
            .font_family(theme::FONT_MONO)
            .child(tab_bar)
            .child(column_header)
            .child(
                div()
                    .id("editor-body")
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(status_bar(&document, &parsed, warning, language))
            .child(rim())
    }
}
