//! The Binary Snippets Library drawer: click an entry to insert it.

use gpui::{div, prelude::*, px, Context, Entity, FontWeight, Window};

use crate::editor::snippets::{self, BinarySnippet};
use crate::i18n::{self, TextKey, SNIPPET_TEXTS};
use crate::state::IdeState;
use crate::theme::{self, rgb};
use crate::ui::{badge, button, card, dir_row, field, on_state_click, rim};

pub struct SnippetsDrawer {
    state: Entity<IdeState>,
    library: Vec<BinarySnippet>,
}

impl SnippetsDrawer {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            library: snippets::library(),
        }
    }
}

impl Render for SnippetsDrawer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = self.state.read(cx).language;
        let rtl = language.is_rtl();
        let t = move |key| i18n::display_text(language, key);
        let header = dir_row(rtl)
            .flex_none()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(t(TextKey::Snippets)),
            )
            .child(
                button(
                    "snippets-close",
                    format!("✕ {}", t(TextKey::Close)),
                    theme::ACCENT_ROSE,
                    false,
                )
                    .on_click(on_state_click(&self.state, IdeState::toggle_snippets)),
            );

        let entries = self
            .library
            .iter()
            .zip(SNIPPET_TEXTS)
            .enumerate()
            .map(|(index, (snippet, (name, description, category)))| {
            div()
                .id(("snippet", index))
                .flex()
                .flex_col()
                .flex_none()
                .gap_1()
                .p_2()
                .rounded(px(14.0))
                .when(rtl, |entry| entry.text_right())
                .border_1()
                .border_color(theme::glass_border())
                .cursor_pointer()
                .hover(|style| style.bg(theme::alpha(theme::ACCENT_VIOLET, 0x24)))
                .active(|style| style.opacity(0.6))
                .on_click(on_state_click(&self.state, move |state| {
                    state.insert_snippet(index)
                }))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(name)),
                )
                .child(
                    dir_row(rtl)
                        .gap_1()
                        .child(badge(t(category), theme::ACCENT_VIOLET))
                        .child(
                            field(rtl, t(TextKey::Bytes), snippet.byte_len().to_string())
                                .text_color(rgb(theme::ACCENT_CYAN)),
                        ),
                )
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(t(description)),
                )
            });

        card()
            .size_full()
            .bg(gpui::rgba(theme::tokens().overlay))
            .text_xs()
            .child(header)
            .child(
                div()
                    .id("snippets-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap_2()
                    .p_2()
                    .overflow_y_scroll()
                    .children(entries),
            )
            .child(rim())
    }
}
