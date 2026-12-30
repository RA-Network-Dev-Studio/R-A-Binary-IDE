//! Compact, noninteractive status bar.
use gpui::{div, prelude::*, px, Context, Entity, Window};
use crate::{i18n, state::{IdeState, SPEEDS}, theme, ui::dir_row};

pub struct Toolbar { state: Entity<IdeState> }
impl Toolbar {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}
impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let t = |key| i18n::display_text(state.language, key);
        let speed = SPEEDS.iter().find(|(_, delay)| *delay == state.execution_speed_ms)
            .map_or("Custom", |(label, _)| *label);
        dir_row(state.is_rtl()).flex_none().w_full().h(px(25.)).px_3()
            .items_center().gap_3().border_t_1().border_color(theme::border())
            .bg(theme::rgb(theme::BG_SECONDARY)).text_xs().text_color(theme::rgb(theme::TEXT_MUTED))
            .child(t(state.status.text_key()))
            .child("·").child(t(state.selected_template.text_key()))
            .child("·").child(speed)
            .child(div().flex_1())
            .child(if state.portable_mode { "Portable · x86-64" } else { "x86-64" })
    }
}
