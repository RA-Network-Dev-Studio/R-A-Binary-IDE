//! The 42px glass titlebar: brand, drag area, theme and language pills and,
//! where the system does not draw them, the caption buttons. Also the File menu
//! button, quick actions, settings gear and account avatar.

use gpui::{
    div, img, prelude::*, px, rgba, Div, Entity, FontWeight, MouseButton, Stateful, Window,
    WindowControlArea,
};

use crate::i18n::{self, TextKey};
use crate::state::{IdeState, ShortcutAction};
use crate::theme::{self, rgb};
use crate::ui::{badge, button, dir_row, hint, on_state_click};

const CAPTION_WIDTH: f32 = 46.0;
/// Distance of the File button from the bar's starting edge, past the brand.
pub const FILE_BUTTON_OFFSET: f32 = 248.0;

/// Which caption button to draw.
#[derive(Clone, Copy)]
enum Caption {
    Min,
    Max,
    Close,
}

fn caption(kind: Caption) -> Stateful<Div> {
    let (id, glyph) = match kind {
        Caption::Min => ("caption-min", "─"),
        Caption::Max => ("caption-max", "□"),
        Caption::Close => ("caption-close", "✕"),
    };
    let hover = match kind {
        Caption::Close => rgba(0xE81123CC),
        Caption::Min | Caption::Max => theme::alpha(theme::TEXT_PRIMARY, 0x1F),
    };
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(CAPTION_WIDTH))
        .h(px(28.0))
        .rounded(px(8.0))
        .text_xs()
        .hover(move |style| style.bg(hover))
        .child(glyph)
}

/// On Windows the system handles the buttons through their hit-test areas, so
/// they have no click handlers. macOS draws its own traffic lights. Linux
/// needs buttons only when the compositor leaves decorations to the app.
/// The buttons beside the brand: the File menu and the debugger shortcuts.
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

fn captions(rtl: bool, window: &Window) -> Option<Div> {
    if cfg!(target_os = "windows") {
        return Some(
            dir_row(rtl)
                .child(caption(Caption::Min).window_control_area(WindowControlArea::Min))
                .child(caption(Caption::Max).window_control_area(WindowControlArea::Max))
                .child(caption(Caption::Close).window_control_area(WindowControlArea::Close)),
        );
    }
    let client_side = cfg!(target_os = "linux")
        && matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        );
    client_side.then(|| {
        dir_row(rtl)
            .child(caption(Caption::Min).on_click(|_, window, _| window.minimize_window()))
            .child(caption(Caption::Max).on_click(|_, window, _| window.zoom_window()))
            .child(caption(Caption::Close).on_click(|_, window, _| window.remove_window()))
    })
}

pub fn render(state: &Entity<IdeState>, app: &IdeState, window: &Window) -> Div {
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
        .child(account(state, rtl, app))
        .children(captions(rtl, window));

    dir_row(rtl)
        .flex_none()
        .items_center()
        .w_full()
        .h(px(theme::TITLEBAR_HEIGHT))
        .px_3()
        // The macOS traffic lights stay on the physical left in both directions.
        .when(cfg!(target_os = "macos"), |bar| bar.pl(px(78.0)))
        .gap_2()
        .bg(rgb(theme::BG_TERTIARY))
        .border_b_1()
        .border_color(theme::glass_border())
        .child(brand)
        .child(actions(state, rtl, app))
        .child(drag)
        .child(switchers)
}
