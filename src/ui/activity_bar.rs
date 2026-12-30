//! Icon rail; clicking its empty space widens it to show labels.
use gpui::{div, prelude::*, px, Context, Entity, Window};

use crate::i18n::{self, TextKey};
use crate::state::{IdeState, SideDrawer};
use crate::theme;
use crate::ui::{button, card, hint, on_state_click, rim};

pub struct ActivityBar {
    state: Entity<IdeState>,
}

impl ActivityBar {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for ActivityBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let language = state.language;
        let wide = state.activity_bar_expanded;
        let item = |id: &'static str, icon: &str, text: &'static str, on: bool,
                    action: fn(&mut IdeState)| {
            let label = if wide { format!("{icon} {text}") } else { icon.to_string() };
            button(id, label, theme::ACCENT_CYAN, on)
                .tooltip(hint(text))
                .on_click(on_state_click(&self.state, action))
        };
        let t = |key| i18n::display_text(language, key);
        div()
            .flex()
            .flex_none()
            .w(px(if wide { 185.0 } else { 48.0 }))
            .child(
                card()
                    .w_full()
                    .p_1()
                    .gap_1()
                    .child(rim())
                    .child(item("bar-explorer", "▤", t(TextKey::Explorer), state.explorer_open && state.side_drawer == SideDrawer::None,
                        IdeState::toggle_explorer))
                    .child(item("bar-github", "⑂", t(TextKey::GitHub), state.side_drawer == SideDrawer::GitHub,
                        |s| s.toggle_side_drawer(SideDrawer::GitHub)))
                    .child(item("bar-extensions", "⊞", t(TextKey::Extensions),
                        state.side_drawer == SideDrawer::Extensions,
                        |s| s.toggle_side_drawer(SideDrawer::Extensions)))
                    .child(item("bar-snippets", "≡", t(TextKey::Snippets), state.snippets_open,
                        IdeState::toggle_snippets))
                    .child(item("bar-vram", "▣", "VRAM", state.vram_window_open,
                        IdeState::toggle_vram))
                    .child(item("bar-debugger", "◇", t(TextKey::Debugger), state.inspector_open,
                        |s| s.inspector_open = !s.inspector_open))
                    // The empty area below the icons.
                    .child(div().id("bar-empty").flex_1().w_full().cursor_pointer()
                        .on_click(on_state_click(&self.state, IdeState::toggle_activity_bar)))
                    .child(item("bar-settings", "⚙︎", t(TextKey::Settings), state.settings_open,
                        IdeState::toggle_settings)),
            )
    }
}
