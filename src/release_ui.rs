use crate::i18n::Language;
use crate::theme::{self, rgb};
use crate::ui::{button, dir_row};
use gpui::{
    div, img, point, prelude::*, px, rgba, size, App, Application, Bounds, ClickEvent, Div, FontWeight,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowOptions,
};

pub fn run_window<V: Render + 'static>(
    title: &'static str,
    width: f32,
    height: f32,
    build: impl FnOnce(&mut Window, &mut gpui::Context<V>) -> V + 'static,
) {
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        theme::set_glass(true);
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(width), px(height))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(14.0))),
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            ..Default::default()
        };
        if let Err(e) = cx.open_window(options, move |window, cx| cx.new(|cx| build(window, cx))) {
            eprintln!("Unable to open release wizard: {e:#}");
            cx.quit();
        } else {
            cx.activate(true);
        }
    });
}

pub fn titlebar(
    title: &'static str,
    language: Language,
    busy: bool,
    switch_theme: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    switch_language: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let rtl = language.is_rtl();
    div()
        .flex()
        .w_full()
        .flex_none()
        .h(px(theme::TITLEBAR_HEIGHT))
        .items_center()
        .px_3()
        .gap_2()
        .bg(rgba(0x00000000))
        .child(crate::ui::titlebar::traffic_lights(busy))
        .child(
            dir_row(rtl)
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap_2()
                .child(img(theme::mark_image()).size(px(32.0)))
                .child(div().font_weight(FontWeight::BOLD).child(title)
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                        crate::ui::window_chrome::begin_move(window);
                        cx.stop_propagation();
                    }))
                .child(
                    crate::ui::window_chrome::drag_region(),
                )
                .child(
                    button("wizard-theme", format!("{} ▾", theme::mode().label()), theme::ACCENT_VIOLET, false)
                        .on_click(switch_theme),
                )
                .child(
                    button("wizard-language", format!("{} ▾", language.display_label()), theme::ACCENT_CYAN, false)
                        .on_click(switch_language),
                ),
        )
}

pub fn progress_bar(fraction: f32, accent: u32) -> Div {
    div()
        .w_full()
        .h(px(12.0))
        .rounded_full()
        .bg(theme::alpha(theme::TEXT_MUTED, 0x25))
        .child(
            div()
                .h_full()
                .w(gpui::relative(fraction.clamp(0.0, 1.0)))
                .rounded_full()
                .bg(rgb(accent)),
        )
}

pub fn shell(language: Language) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(rgb(theme::BG_PRIMARY))
        .text_color(rgb(theme::TEXT_PRIMARY))
        .text_sm().font_family("Segoe UI")
        .when(language.is_rtl(), |d| d.text_right())
}
