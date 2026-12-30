use gpui::{div, prelude::*, Div, MouseButton, Window};

pub fn drag_region() -> Div {
    div().flex_1().h_full().on_mouse_down(MouseButton::Left, |_, window, cx| {
        begin_move(window);
        cx.stop_propagation();
    })
}

#[cfg(windows)]
#[repr(C)]
struct Point { x: i32, y: i32 }

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetActiveWindow() -> isize;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ReleaseCapture() -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, label: *const u16) -> i32;
    fn TrackPopupMenu(menu: isize, flags: u32, x: i32, y: i32, reserved: i32, hwnd: isize, rect: *const u8) -> u32;
    fn DestroyMenu(menu: isize) -> i32;
}

pub fn begin_move(window: &mut Window) {
    #[cfg(windows)]
    unsafe {
        let hwnd = GetActiveWindow();
        if hwnd != 0 {
            ReleaseCapture();
            // Let Windows enter its native move loop after the GPUI mouse event.
            PostMessageW(hwnd, 0x0112, 0xF012, 0);
        }
    }
    #[cfg(not(windows))]
    window.start_window_move();
    #[cfg(windows)]
    let _ = window;
}

pub fn choose(labels: &[&str], selected: usize) -> Option<usize> {
    #[cfg(windows)]
    unsafe {
        let hwnd = GetActiveWindow();
        let menu = CreatePopupMenu();
        if hwnd == 0 || menu == 0 { if menu != 0 { DestroyMenu(menu); } return None; }
        for (index, label) in labels.iter().enumerate() {
            let text: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
            let flags = if index == selected { 0x8 } else { 0 };
            AppendMenuW(menu, flags, index + 1, text.as_ptr());
        }
        let mut point = Point { x: 0, y: 0 };
        GetCursorPos(&mut point);
        let value = TrackPopupMenu(menu, 0x100 | 0x80, point.x, point.y, 0, hwnd, std::ptr::null());
        DestroyMenu(menu);
        return value.checked_sub(1).map(|i| i as usize).filter(|i| *i < labels.len());
    }
    #[cfg(not(windows))]
    { Some((selected + 1) % labels.len()) }
}

pub fn theme_choice(current: crate::theme::ThemeMode) -> Option<crate::theme::ThemeMode> {
    use crate::theme::ThemeMode::*;
    let options = [NeonMidnightDark, FrostedIceLight];
    choose(&options.map(|v| v.label()), usize::from(current == FrostedIceLight)).map(|i| options[i])
}

pub fn language_choice(current: crate::i18n::Language) -> Option<crate::i18n::Language> {
    let options = crate::i18n::Language::ALL;
    choose(&options.map(|v| v.label()), options.iter().position(|v| *v == current).unwrap_or(0))
        .map(|i| options[i])
}
