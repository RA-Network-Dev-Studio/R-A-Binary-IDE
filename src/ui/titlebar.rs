//! The 42px glass titlebar: brand, drag area, theme and language pills and,
//! the physical-left traffic lights. Also the File menu
//! button, quick actions, settings gear and account avatar.

use gpui::{
    div, img, prelude::*, px, rgba, Div, Entity, FontWeight, MouseButton, Window,
    WindowControlArea,
};

use crate::i18n::{self, TextKey};
use crate::state::{IdeState, ShortcutAction};
use crate::theme::{self, rgb};
use crate::ui::{badge, button, dir_row, hint, on_state_click};

pub const TRAFFIC_LIGHT_GUTTER: f32 = 64.0;
/// Distance of the File button from the bar's starting edge, past the brand.
pub const FILE_BUTTON_OFFSET: f32 = 248.0;

/// Shared custom titlebar controls. Native macOS traffic lights occupy the
/// same left-hand gutter; other platforms use GPUI click events.
pub fn traffic_lights(busy: bool) -> Div {
    let circle = |id: &'static str, glyph: &'static str, color: u32| {
        div()
            .id(id)
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(12.0))
            .rounded_full()
            .bg(gpui::rgb(color))
            .text_color(rgba(0x00000000))
            .text_size(px(10.0))
            .font_weight(FontWeight::BOLD)
            .cursor_pointer()
            .hover(|style| style.text_color(rgba(0x402020C0)))
            .child(glyph)
    };
    let group = div()
        .flex()
        .flex_none()
        .w(px(56.0))
        .items_center()
        .gap(px(8.0));
    if cfg!(target_os = "macos") {
        return group;
    }
    group
        .child(circle("caption-close", "×", 0xFF5F56).when(!busy, |button| {
            button.on_click(|_, window, _| window.remove_window())
        }).when(busy, |button| button.opacity(0.45)))
        .child(circle("caption-min", "−", 0xFFBD2E)
            .on_click(|_, window, _| window.minimize_window()))
        .child(circle("caption-max", "+", 0x27C93F)
            .on_click(|_, window, _| window.zoom_window()))
}

fn actions(state: &Entity<IdeState>, rtl: bool, app: &IdeState) -> Div {
    let language = app.language;
    let t = |key| i18n::text(language, key);
    let action = |id: &'static str, label: String, key, run: fn(&mut IdeState)| {
        button(id, label, theme::ACCENT_CYAN, false)
            .tooltip(hint(t(key)))
            .on_click(on_state_click(state, run))
    };
    dir_row(rtl)
        .flex_none()
        .items_center()
        .gap_1()
        .child(
            button(
                "file-menu-button",
                t(TextKey::FileMenu),
                theme::ACCENT_VIOLET,
                app.file_menu_open,
            )
            .on_click(on_state_click(state, IdeState::toggle_file_menu)),
        )
        .child(action(
            "top-new",
            "+ .ra-bin".into(),
            TextKey::NewRaBinFile,
            IdeState::new_untitled_file,
        ))
        .child(action(
            "top-run",
            format!("▶ {}", app.shortcuts.key(ShortcutAction::Run)),
            TextKey::RunPause,
            IdeState::toggle_run,
        ))
        .child(action(
            "top-step",
            format!("⏭ {}", app.shortcuts.key(ShortcutAction::Step)),
            TextKey::StepForward,
            IdeState::step,
        ))
        .child(action(
            "top-back",
            "⏮".into(),
            TextKey::StepBack,
            IdeState::step_back,
        ))
        .child(action(
            "top-reset",
            format!("↺ {}", app.shortcuts.key(ShortcutAction::Reset)),
            TextKey::Reset,
            IdeState::reset,
        ))
        .child(
            button(
                "top-python",
                format!(
                    "🐍 Python ({})",
                    app.shortcuts.key(ShortcutAction::Translator)
                ),
                theme::ACCENT_VIOLET,
                app.python_translator_open,
            )
            .tooltip(hint(t(TextKey::PythonTranslator)))
            .on_click(on_state_click(state, IdeState::toggle_python_translator)),
        )
}

/// The settings gear and the account avatar with its online dot.
fn account(state: &Entity<IdeState>, rtl: bool, app: &IdeState) -> Div {
    let language = app.language;
    let user = app.account.connected_user.as_ref();
    let accent = user.map_or(theme::ACCENT_CYAN, |u| u.avatar_accent_color);
    let initials = user.map_or("RA", |u| u.avatar_initials.as_str()).to_owned();
    let tooltip = user.map_or_else(
        || i18n::text(language, TextKey::NotConnected).to_owned(),
        |u| format!("{} · {}", u.display_name, u.provider.name()),
    );
    let avatar = div()
        .id("avatar")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded_full()
        .border_1()
        .border_color(theme::alpha(accent, 0xCC))
        .bg(theme::alpha(accent, 0x14))
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .child(initials)
        .when_some(user, |avatar, user| {
            avatar.child(
                div()
                    .absolute()
                    .bottom_0()
                    .right(px(-7.0))
                    .px_1()
                    .rounded_full()
                    .bg(rgb(theme::ACCENT_EMERALD))
                    .text_color(gpui::rgb(0x10231B))
                    .text_xs()
                    .child(user.provider.badge()),
            )
        })
        .tooltip(hint(tooltip))
        .on_click(on_state_click(state, IdeState::open_account));
    dir_row(rtl)
        .flex_none()
        .items_center()
        .gap_2()
        .child(
            button("settings-gear", "⚙", theme::ACCENT_CYAN, app.settings_open)
                .tooltip(hint(i18n::text(language, TextKey::Settings)))
                .on_click(on_state_click(state, IdeState::toggle_settings)),
        )
        .child(avatar)
}

pub fn render(state: &Entity<IdeState>, app: &IdeState, _window: &Window) -> Div {
    let rtl = app.is_rtl();
    let language = app.language.label();
    let brand = dir_row(rtl)
        .flex_none()
        .items_center()
        .gap_2()
        .child(img(theme::logo_image()).size(px(28.0)))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .child("R&A Binary IDE"),
        )
        .child(badge("x86-64", theme::ACCENT_CYAN))
        .when(app.portable_mode, |brand| {
            brand.child(badge("PORTABLE", theme::ACCENT_EMERALD))
        });

    let drag = div()
        .flex_1()
        .h_full()
        .window_control_area(WindowControlArea::Drag)
        .when(cfg!(target_os = "linux"), |area| {
            area.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
        });

    let switchers = dir_row(rtl)
        .flex_none()
        .items_center()
        .gap_2()
        .child(
            button("theme", theme::mode().label(), theme::ACCENT_VIOLET, false)
                .on_click(on_state_click(state, IdeState::toggle_theme)),
        )
        .child(
            button("language", language, theme::ACCENT_CYAN, false)
                .on_click(on_state_click(state, IdeState::cycle_language)),
        )
        .child(account(state, rtl, app));

    div()
        .flex()
        .flex_none()
        .items_center()
        .w_full()
        .h(px(theme::TITLEBAR_HEIGHT))
        .px_3()
        .gap_2()
        .bg(rgba(0x00000000))
        .child(traffic_lights(false))
        .child(
            dir_row(rtl)
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap_2()
                .child(brand)
                .child(actions(state, rtl, app))
                .child(drag)
                .child(switchers),
        )
}
