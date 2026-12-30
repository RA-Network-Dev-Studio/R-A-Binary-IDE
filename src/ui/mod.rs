//! UI components and the small widgets they share.

pub mod activity_bar;
pub mod console_pane;
pub mod editor_pane;
pub mod explorer_pane;
pub mod inspector_pane;
pub mod overlays;
pub mod python_translator_pane;
pub mod side_panels;
pub mod snippets_drawer;
pub mod titlebar;
pub mod toolbar;
pub mod vram_window;
pub mod workspace;
pub mod window_chrome;

use gpui::{
    div, prelude::*, px, AnyView, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight,
    SharedString, Stateful, Window,
};

use crate::state::IdeState;
use crate::theme::{self, rgb};

/// A flex row that runs right to left in RTL languages. Never use it for
/// bits, addresses, registers or disassembly.
pub fn dir_row(rtl: bool) -> Div {
    div()
        .flex()
        .when(rtl, |row| row.flex_row_reverse().text_right())
}

/// A translated label beside an LTR value, ordered by the layout direction.
pub fn field(rtl: bool, label: &'static str, value: impl Into<SharedString>) -> Div {
    dir_row(rtl)
        .flex_none()
        .gap_1()
        .child(label)
        .child(value.into())
}

/// The frame of a Liquid Glass card. Add `rim()` as a child for the highlight.
pub fn card() -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .rounded(px(theme::CARD_RADIUS))
        .border_1()
        .border_color(theme::glass_border())
        .shadow(theme::card_shadow())
}

/// The 1px specular highlight along the top edge of a card.
pub fn rim() -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(theme::CARD_RADIUS))
        .right(px(theme::CARD_RADIUS))
        .h(px(1.0))
        .bg(gpui::rgba(theme::tokens().rim))
}

/// The hover hint of a button.
struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(4.0))
            .border_1()
            .border_color(theme::border())
            .bg(gpui::rgba(theme::tokens().overlay))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .text_xs()
            .child(self.0.clone())
    }
}

/// Builds the argument for `.tooltip(...)`.
pub fn hint(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// An accent-tinted button with hover and pressed states.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    accent: u32,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(26.0))
        .px_2()
        .rounded(px(4.0))
        .border_1()
        .border_color(if selected { theme::alpha(accent, 0x88) } else { theme::border() })
        .bg(if selected { theme::alpha(accent, 0x24) } else { theme::alpha(theme::BG_SECONDARY, 0) })
        .text_color(rgb(if selected { accent } else { theme::TEXT_PRIMARY }))
        .text_xs()
        .font_weight(FontWeight::NORMAL)
        .cursor_pointer()
        .hover(move |style| style.bg(theme::alpha(accent, 0x30)))
        .active(|style| style.opacity(0.6))
        .child(label.into())
}

/// A small non-interactive label pill.
pub fn badge(label: impl Into<SharedString>, _accent: u32) -> Div {
    div()
        .flex_none()
        .px_2()
        .rounded(px(4.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::alpha(theme::BG_SECONDARY, 0))
        .text_color(rgb(theme::TEXT_MUTED))
        .text_xs()
        .child(label.into())
}

/// A click handler that mutates the shared state and notifies its observers.
pub fn on_state_click(
    state: &Entity<IdeState>,
    action: impl Fn(&mut IdeState) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_event, _window, cx| {
        state.update(cx, |state, cx| {
            action(state);
            cx.notify();
        });
    }
}
