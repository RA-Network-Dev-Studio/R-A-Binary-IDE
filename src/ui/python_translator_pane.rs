use crate::editor::BinaryLine;
use crate::i18n::TextKey;
use crate::state::IdeState;
use crate::theme::{self, rgb};
use crate::translator::{
    ai_client::{AiProvider, AiStatus},
    decompiler::{decompile, PythonTranslation},
};
use crate::ui::{badge, button, card, dir_row, on_state_click, rim};
use gpui::{
    div, prelude::*, px, ClipboardItem, Context, Div, Entity, FocusHandle, FontWeight,
    HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent, ScrollHandle, StyledText, Window,
};
use std::ops::Range;

pub const WIDTH: f32 = 360.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    ApiKey,
    Endpoint,
    Model,
}

pub struct PythonTranslatorPane {
    state: Entity<IdeState>,
    focus: FocusHandle,
    field: Option<Field>,
    caret: usize,
    select_all: bool,
    scroll: ScrollHandle,
    cached_lines: Vec<BinaryLine>,
    translation: PythonTranslation,
    followed: (usize, Option<usize>),
    last_ai_mode: bool,
    showing_answer: bool,
}

impl PythonTranslatorPane {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            focus: cx.focus_handle(),
            field: None,
            caret: 0,
            select_all: false,
            scroll: ScrollHandle::new(),
            cached_lines: Vec::new(),
            translation: PythonTranslation::default(),
            followed: (usize::MAX, None),
            last_ai_mode: false,
            showing_answer: false,
        }
    }

    fn field_value(state: &IdeState, field: Field) -> &str {
        match field {
            Field::ApiKey => state.ai_config.api_key(),
            Field::Endpoint => &state.ai_config.ollama_endpoint,
            Field::Model if state.ai_config.provider == AiProvider::GoogleAiStudio => {
                &state.ai_config.google_model
            }
            Field::Model => &state.ai_config.ollama_model,
        }
    }

    fn field_value_mut(state: &mut IdeState, field: Field) -> Option<&mut String> {
        match field {
            Field::ApiKey => state.ai_config.api_key_mut(),
            Field::Endpoint => Some(&mut state.ai_config.ollama_endpoint),
            Field::Model if state.ai_config.provider == AiProvider::GoogleAiStudio => {
                Some(&mut state.ai_config.google_model)
            }
            Field::Model => Some(&mut state.ai_config.ollama_model),
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.field else {
            return;
        };
        if !self.focus.is_focused(window) {
            return;
        }
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        if modifiers.alt {
            return;
        }
        let current = Self::field_value(self.state.read(cx), field).to_owned();
        self.caret = self.caret.min(current.len());
        while !current.is_char_boundary(self.caret) {
            self.caret -= 1;
        }
        if key.key == "escape" || key.key == "enter" {
            self.field = None;
            self.select_all = false;
            self.state.update(cx, |s, cx| {
                s.save_ai_config();
                cx.notify();
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if modifiers.secondary() && key.key == "a" {
            self.select_all = true;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let replacement = if modifiers.secondary() && key.key == "v" {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .map(|text| text.trim().to_owned())
        } else if modifiers.control || modifiers.platform {
            return;
        } else {
            match key.key.as_str() {
                "left" => {
                    self.caret = current[..self.caret]
                        .char_indices()
                        .next_back()
                        .map_or(0, |(pos, _)| pos);
                    self.select_all = false;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "right" => {
                    self.caret += current[self.caret..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8);
                    self.select_all = false;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "home" => {
                    self.caret = 0;
                    self.select_all = false;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "end" => {
                    self.caret = current.len();
                    self.select_all = false;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "backspace" | "delete" => Some(String::new()),
                _ => key.key_char.clone(),
            }
        };
        let Some(replacement) = replacement else {
            return;
        };
        let replacement: String = replacement.chars().filter(|c| !c.is_control()).collect();
        let range = if self.select_all {
            0..current.len()
        } else if key.key == "backspace" {
            current[..self.caret]
                .char_indices()
                .next_back()
                .map_or(0, |(pos, _)| pos)..self.caret
        } else if key.key == "delete" {
            self.caret
                ..self.caret
                    + current[self.caret..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8)
        } else {
            self.caret..self.caret
        };
        let mut next = current;
        let next_caret = range.start + replacement.len();
        next.replace_range(range, &replacement);
        if next.len() <= 4096 {
            self.caret = next_caret;
            self.select_all = false;
            self.state.update(cx, |state, cx| {
                if let Some(value) = Self::field_value_mut(state, field) {
                    *value = next;
                }
                state.ai_session.invalidate();
                state.save_ai_config();
                cx.notify();
            });
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn input(
        &self,
        field: Field,
        state: &IdeState,
        label: &str,
        hint: &str,
        cx: &Context<Self>,
    ) -> Div {
        let value = Self::field_value(state, field);
        let active = self.field == Some(field);
        let cursor = self.caret.min(value.len());
        let shown = if value.is_empty() {
            hint.to_owned()
        } else if field == Field::ApiKey {
            let count = value.chars().count();
            let mut masked = "•".repeat(count.min(24));
            if count > 24 {
                masked.push('…');
            }
            masked
        } else {
            value.to_owned()
        };
        let display = if active
            && !value.is_empty()
            && field != Field::ApiKey
            && value.is_char_boundary(cursor)
        {
            let mut text = shown;
            text.insert(cursor, '│');
            text
        } else if active && field == Field::ApiKey {
            format!("{shown}│")
        } else {
            shown
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when(state.is_rtl(), |d| d.text_right())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(if active {
                        rgb(theme::ACCENT_CYAN)
                    } else {
                        theme::glass_border()
                    })
                    .bg(theme::alpha(theme::BG_TERTIARY, 0x70))
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_family(theme::FONT_MONO)
                    .text_color(rgb(if value.is_empty() {
                        theme::TEXT_MUTED
                    } else {
                        theme::TEXT_PRIMARY
                    }))
                    .when(active && self.select_all, |d| {
                        d.bg(theme::alpha(theme::ACCENT_VIOLET, 0x66))
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_text()
                    .child(display)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |pane, _: &MouseDownEvent, window, cx| {
                            pane.field = Some(field);
                            pane.caret = Self::field_value(pane.state.read(cx), field).len();
                            pane.select_all = false;
                            window.focus(&pane.focus);
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ),
            )
    }
}

fn highlights(line: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut result = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let byte = bytes[i];
        let color = match byte {
            b'#' => {
                i = bytes.len();
                Some(theme::TEXT_MUTED)
            }
            b'\'' | b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == byte {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                Some(theme::ACCENT_EMERALD)
            }
            b'0'..=b'9' => {
                i += 1;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                Some(theme::ACCENT_AMBER)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                match &line[start..i] {
                    "def" | "class" | "while" | "for" | "if" | "elif" | "else" | "return"
                    | "break" | "continue" | "import" | "global" | "raise" | "not" | "and"
                    | "or" | "in" | "is" | "pass" => Some(theme::ACCENT_VIOLET),
                    "print" | "input" | "exit" | "plot" | "len" | "bytes" | "int" | "True"
                    | "False" | "None" => Some(theme::ACCENT_CYAN),
                    _ => None,
                }
            }
            _ => {
                i += line[i..].chars().next().unwrap().len_utf8();
                None
            }
        };
        if let Some(color) = color {
            result.push((
                start..i,
                HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                },
            ));
        }
    }
    result
}

impl Render for PythonTranslatorPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        if self.cached_lines != state.document.lines() {
            self.cached_lines = state.document.lines().to_vec();
            self.translation = decompile(&state.document);
            self.followed = (usize::MAX, None);
        }
        let rtl = state.is_rtl();
        let t = |key| state.t(key);
        let cursor = state.document.cursor_line();
        let executed = state.document.active_exec_line;
        let draft = &self.translation.code;
        let matching = state.ai_session.source == *draft;
        let answer = match &state.ai_session.status {
            AiStatus::Ready(answer) if matching && state.ai_enhanced => Some(answer),
            _ => None,
        };
        let code = answer.map_or(draft.as_str(), |answer| answer.code.as_str());
        let mode_changed = state.ai_enhanced != self.last_ai_mode;
        let answer_changed = answer.is_some() != self.showing_answer;
        self.last_ai_mode = state.ai_enhanced;
        self.showing_answer = answer.is_some();
        if answer_changed && answer.is_some() {
            self.scroll.scroll_to_top_of_item(0);
        }
        let mut sources = vec![None; code.lines().count()];
        if answer.is_none() {
            for mapping in &self.translation.mappings {
                if let Some(line) = sources.get_mut(mapping.python_line) {
                    *line = Some(mapping.binary_line);
                }
            }
            if self.followed != (cursor, executed) || mode_changed || answer_changed {
                let source = if executed != self.followed.1 {
                    executed.unwrap_or(cursor)
                } else {
                    cursor
                };
                if let Some(index) = sources.iter().position(|&line| line == Some(source)) {
                    self.scroll.scroll_to_item(index);
                }
                self.followed = (cursor, executed);
            }
        }
        let rows =
            code.lines()
                .enumerate()
                .map(|(index, line)| {
                    let executing = executed.is_some() && sources[index] == executed;
                    let selected = sources[index] == Some(cursor);
                    div()
                        .flex()
                        .flex_none()
                        .min_h(px(18.0))
                        .whitespace_nowrap()
                        .items_center()
                        .border_l_2()
                        .border_color(if executing {
                            rgb(theme::ACCENT_EMERALD)
                        } else if selected {
                            rgb(theme::ACCENT_CYAN)
                        } else {
                            theme::alpha(theme::TEXT_MUTED, 0)
                        })
                        .when(executing || selected, |d| {
                            d.bg(theme::alpha(
                                if executing {
                                    theme::ACCENT_EMERALD
                                } else {
                                    theme::ACCENT_CYAN
                                },
                                0x32,
                            ))
                        })
                        .child(
                            div()
                                .w(px(38.0))
                                .flex_none()
                                .text_right()
                                .pr_2()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{}", index + 1)),
                        )
                        .child(div().flex_none().child(
                            StyledText::new(line.to_owned()).with_highlights(highlights(line)),
                        ))
                })
                .collect::<Vec<_>>();
        let clipboard = code.to_owned();
        let mut panel = card()
            .flex_none()
            .w(px(WIDTH))
            .min_w(px(WIDTH))
            .min_h_0()
            .h_full()
            .gap_2()
            .p_2()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(rim())
            .child(
                dir_row(rtl)
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_sm()
                            .child(t(TextKey::PythonTranslator)),
                    )
                    .child(badge("PYTHON 3", theme::ACCENT_EMERALD))
                    .child(
                        button("python-close", "✕", theme::ACCENT_ROSE, false).on_click(
                            on_state_click(&self.state, IdeState::toggle_python_translator),
                        ),
                    ),
            )
            .child(
                dir_row(rtl)
                    .items_center()
                    .gap_1()
                    .child(
                        button(
                            "python-live",
                            t(TextKey::InstantLive),
                            theme::ACCENT_CYAN,
                            !state.ai_enhanced,
                        )
                        .on_click(on_state_click(&self.state, |s| s.ai_enhanced = false)),
                    )
                    .child(
                        button(
                            "python-ai",
                            t(TextKey::AiEnhanced),
                            theme::ACCENT_VIOLET,
                            state.ai_enhanced,
                        )
                        .on_click(on_state_click(&self.state, |s| s.ai_enhanced = true)),
                    )
                    .child(
                        button(
                            "python-copy",
                            t(TextKey::CopyCode),
                            theme::ACCENT_EMERALD,
                            false,
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(clipboard.clone()))
                        }),
                    ),
            );
        if state.ai_enhanced {
            let providers = AiProvider::ALL
                .into_iter()
                .enumerate()
                .map(|(index, provider)| {
                    button(
                        ("ai-provider", index),
                        provider.label(),
                        theme::ACCENT_CYAN,
                        state.ai_config.provider == provider,
                    )
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.field = None;
                        pane.select_all = false;
                        pane.state.update(cx, |s, cx| {
                            s.set_ai_provider(provider);
                            cx.notify();
                        });
                        cx.notify();
                    }))
                });
            let mut controls = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(dir_row(rtl).gap_1().children(providers));
            if state.ai_config.provider == AiProvider::OllamaLocal {
                controls = controls
                    .child(self.input(
                        Field::Endpoint,
                        state,
                        t(TextKey::OllamaEndpoint),
                        "http://localhost:11434/api/generate",
                        cx,
                    ))
                    .child(self.input(
                        Field::Model,
                        state,
                        t(TextKey::AiModel),
                        "qwen2.5-coder:7b",
                        cx,
                    ));
            } else {
                controls = controls.child(self.input(
                    Field::ApiKey,
                    state,
                    t(TextKey::ApiKeyPlaceholder),
                    t(TextKey::ApiKeyPlaceholder),
                    cx,
                ));
                if state.ai_config.provider == AiProvider::GoogleAiStudio {
                    controls = controls.child(self.input(
                        Field::Model,
                        state,
                        t(TextKey::AiModel),
                        "gemini-flash-latest",
                        cx,
                    ));
                }
            }
            let (status, accent) = match &state.ai_session.status {
                AiStatus::Idle => (t(TextKey::AiIdle), theme::TEXT_MUTED),
                AiStatus::Translating => (t(TextKey::AiTranslating), theme::ACCENT_AMBER),
                AiStatus::Ready(_) if matching => (t(TextKey::AiReady), theme::ACCENT_EMERALD),
                AiStatus::Ready(_) => (t(TextKey::AiStale), theme::ACCENT_AMBER),
                AiStatus::Error(_) => (t(TextKey::StatusError), theme::ACCENT_ROSE),
            };
            let pending = state.ai_session.pending();
            controls = controls
                .child(
                    dir_row(rtl)
                        .items_center()
                        .gap_1()
                        .child(
                            button(
                                "ai-refine",
                                t(TextKey::RefineWithAi),
                                theme::ACCENT_VIOLET,
                                false,
                            )
                            .when(pending, |b| b.opacity(0.5))
                            .on_click(on_state_click(
                                &self.state,
                                |s| {
                                    if !s.ai_session.pending() {
                                        s.refine_with_ai();
                                    }
                                },
                            )),
                        )
                        .child(badge(status, accent)),
                )
                .when_some(
                    match &state.ai_session.status {
                        AiStatus::Error(error) => Some(error.clone()),
                        _ => None,
                    },
                    |d, error| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::ACCENT_ROSE))
                                .child(error),
                        )
                    },
                );
            panel = panel.child(controls);
        }
        panel = panel.child(
            div()
                .id("python-code-scroll")
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .font_family(theme::FONT_MONO)
                .text_xs()
                .bg(rgb(theme::BG_PRIMARY))
                .rounded(px(8.0))
                .py_1()
                .children(rows),
        );
        if let Some(answer) = answer {
            panel = panel.child(
                div()
                    .id("ai-explanation")
                    .max_h(px(110.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .when(rtl, |d| d.text_right())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(TextKey::AiExplanation)),
                    )
                    .child(answer.explanation.clone()),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highlighting_handles_unicode_and_quoted_comments() {
        let line = "print('שלום # text') # comment";
        let ranges = highlights(line);
        assert_eq!(ranges.len(), 3);
        assert!(ranges
            .iter()
            .all(|(r, _)| line.is_char_boundary(r.start) && line.is_char_boundary(r.end)));
    }
}
