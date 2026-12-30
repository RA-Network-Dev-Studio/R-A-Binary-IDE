//! The 42px glass titlebar: brand, drag area, theme and language pills and,
//! the physical-left traffic lights. Also the File menu
//! button, quick actions, settings gear and account avatar.

use gpui::{
    div, img, prelude::*, px, rgba, Div, Entity, FontWeight, MouseButton, Window,
};

use crate::i18n::{self, TextKey};
use crate::state::{IdeState, ShortcutAction, TopMenu, Template, SPEEDS, SideDrawer};
use crate::theme;
use crate::ui::{button, dir_row, on_state_click};

pub const TRAFFIC_LIGHT_GUTTER: f32 = 64.0;
/// Distance of the File button from the bar's starting edge, past the brand.
pub const FILE_BUTTON_OFFSET: f32 = 184.0;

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

pub fn render(state: &Entity<IdeState>, app: &IdeState, _window: &Window) -> Div {
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(app.language, key);
    let brand = dir_row(rtl)
        .flex_none().w(px(176.0)).items_center().gap_2()
        .child(img(theme::mark_image()).size(px(26.0)))
        .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child("R&A Binary IDE"))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            crate::ui::window_chrome::begin_move(window);
            cx.stop_propagation();
        });
    let menu_button = |id, label: &str, active, action: fn(&mut IdeState)| {
        button(id, label.to_owned(), theme::ACCENT_BLUE, active)
            .w(px(82.0)).border_0()
            .on_click(on_state_click(state, action))
    };
    let menus = dir_row(rtl).flex_none().items_center().gap_1()
        .child(menu_button("file", t(TextKey::FileMenu), app.file_menu_open, IdeState::toggle_file_menu))
        .child(menu_button("run-menu", t(TextKey::MenuRun), app.chrome_menu == Some(TopMenu::Run),
            |s| s.toggle_chrome_menu(TopMenu::Run)))
        .child(menu_button("view-menu", t(TextKey::MenuView), app.chrome_menu == Some(TopMenu::View),
            |s| s.toggle_chrome_menu(TopMenu::View)))
        .child(menu_button("settings-menu", t(TextKey::Settings), app.settings_open,
            |s| { s.chrome_menu = None; s.toggle_settings(); }));
    div().flex().flex_none().items_center().w_full().h(px(theme::TITLEBAR_HEIGHT))
        .px_3().gap_2().bg(theme::rgb(theme::BG_PRIMARY))
        .border_b_1().border_color(theme::border())
        .child(traffic_lights(false))
        .child(dir_row(rtl).flex_1().min_w_0().h_full().items_center().gap_2()
            .child(brand).child(menus).child(crate::ui::window_chrome::drag_region()))
}

pub fn menu(state: &Entity<IdeState>, app: &IdeState) -> Option<Div> {
    let selection = app.chrome_menu?;
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(app.language, key);
    let item = |id, key, action: fn(&mut IdeState)| {
        button(id, t(key), theme::ACCENT_BLUE, false).justify_start()
            .on_click(on_state_click(state, move |s| { s.chrome_menu = None; action(s); }))
    };
    let shortcut = |key, action| format!("{}    {}", t(key), app.shortcuts.key(action));
    let command = |id, label: String, action: fn(&mut IdeState)| {
        button(id, label, theme::ACCENT_BLUE, false).justify_start()
            .on_click(on_state_click(state, move |s| { s.chrome_menu = None; action(s); }))
    };
    let section = |label: &str| div().px_2().pt_2().text_xs().text_color(theme::rgb(theme::TEXT_MUTED)).child(label.to_owned());
    let mut panel = div().id("chrome-menu").absolute().top(px(theme::TITLEBAR_HEIGHT))
        .w(px(274.0)).max_h(px(620.0)).overflow_y_scroll().p_2().gap_1().flex().flex_col()
        .rounded(px(5.0)).border_1().border_color(theme::border())
        .bg(theme::rgb(theme::BG_SECONDARY)).occlude();
    let offset = 12.0 + FILE_BUTTON_OFFSET + if rtl { 0.0 } else { TRAFFIC_LIGHT_GUTTER }
        + if selection == TopMenu::Run { 86.0 } else { 172.0 };
    panel = if rtl { panel.right(px(offset)) } else { panel.left(px(offset)) };
    match selection {
        TopMenu::Run => {
            panel = panel
                .child(command("menu-run", shortcut(TextKey::Run, ShortcutAction::Run), IdeState::run))
                .child(item("menu-pause", TextKey::Pause, IdeState::pause))
                .child(command("menu-step", shortcut(TextKey::StepForward, ShortcutAction::Step), IdeState::step))
                .child(command("menu-back", shortcut(TextKey::StepBack, ShortcutAction::Back), IdeState::step_back))
                .child(command("menu-breakpoint", shortcut(TextKey::ToggleBreakpoint, ShortcutAction::Breakpoint), IdeState::toggle_breakpoint_at_cursor))
                .child(command("menu-reset", shortcut(TextKey::Reset, ShortcutAction::Reset), IdeState::reset))
                .child(section(t(TextKey::Templates)));
            for (index, template) in [Template::EmptyBinary, Template::HelloConsole, Template::CounterLoop, Template::PixelGradient, Template::InteractiveEcho].into_iter().enumerate() {
                panel = panel.child(button(("template", index), t(template.text_key()), theme::ACCENT_BLUE, app.selected_template == template).justify_start()
                    .on_click(on_state_click(state, move |s| { s.chrome_menu = None; s.load_template(template); })));
            }
            panel = panel.child(section(t(TextKey::DefaultSpeed))).child(dir_row(rtl).gap_1().children(
                SPEEDS.into_iter().map(|(label, speed)| button(("run-speed", speed as usize), label, theme::ACCENT_BLUE, app.execution_speed_ms == speed)
                    .on_click(on_state_click(state, move |s| { s.chrome_menu = None; s.set_speed(speed); })))));
        }
        TopMenu::View => {
            panel = panel
                .child(item("view-explorer", TextKey::Explorer, IdeState::toggle_explorer))
                .child(item("view-debugger", TextKey::Debugger, |s| s.inspector_open = !s.inspector_open))
                .child(item("view-snippets", TextKey::Snippets, IdeState::toggle_snippets))
                .child(item("view-python", TextKey::PythonTranslator, IdeState::toggle_python_translator))
                .child(item("view-github", TextKey::GitHub, |s| s.toggle_side_drawer(SideDrawer::GitHub)))
                .child(item("view-extensions", TextKey::Extensions, |s| s.toggle_side_drawer(SideDrawer::Extensions)))
                .child(button("view-vram", "VRAM", theme::ACCENT_BLUE, app.vram_window_open).justify_start()
                    .on_click(on_state_click(state, |s| { s.chrome_menu = None; s.toggle_vram(); })))
                .child(item("view-console", TextKey::TerminalOutput, IdeState::toggle_console_expanded))
                .child(button("view-account", app.account.connected_user.as_ref().map_or_else(|| t(TextKey::Account).to_owned(), |u| format!("{} · {}", t(TextKey::Account), u.display_name)), theme::ACCENT_BLUE, false).justify_start()
                    .on_click(on_state_click(state, |s| { s.chrome_menu = None; s.open_account(); })));
        }
    }
    Some(div().absolute().top_0().bottom_0().left_0().right_0().child(div().id("chrome-menu-backdrop").size_full()
        .occlude().on_click(on_state_click(state, |s| s.chrome_menu = None)).child(panel)))
}
