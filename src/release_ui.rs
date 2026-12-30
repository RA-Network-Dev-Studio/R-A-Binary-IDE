use crate::i18n::{text, Language, TextKey};
use crate::theme::{self, rgb};
use crate::ui::{button, dir_row};
use gpui::{
    div, img, point, prelude::*, px, size, App, Application, Bounds, ClickEvent, Div, FontWeight,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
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
    dir_row(rtl)
        .w_full()
        .h(px(theme::TITLEBAR_HEIGHT))
        .items_center()
        .px_3()
        .gap_2()
        .bg(rgb(theme::BG_TERTIARY))
        .border_b_1()
        .border_color(theme::glass_border())
        .child(img(theme::logo_image()).size(px(28.0)))
        .child(div().font_weight(FontWeight::BOLD).child(title))
        .child(
            div()
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            button(
                "wizard-theme",
                theme::mode().label(),
                theme::ACCENT_VIOLET,
                false,
            )
            .on_click(switch_theme),
        )
        .child(
            button(
                "wizard-language",
                language.label(),
                theme::ACCENT_CYAN,
                false,
            )
            .on_click(switch_language),
        )
        .when(!busy, |bar| {
            bar.child(
                button("wizard-close", "✕", theme::ACCENT_ROSE, false)
                    .tooltip(crate::ui::hint(text(language, TextKey::Close)))
                    .on_click(|_, window, _| window.remove_window()),
            )
        })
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
        .text_sm()
        .when(language.is_rtl(), |d| d.text_right())
}
