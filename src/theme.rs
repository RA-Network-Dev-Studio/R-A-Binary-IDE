//! The active theme, as GPUI colors, and the layout constants.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use gpui::{point, px, rgba, BoxShadow, Image, ImageFormat, Rgba};

pub use crate::palette::{
    ThemeMode, ThemeTokens, ACCENT_AMBER, ACCENT_BLUE, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ORANGE,
    ACCENT_ROSE, ACCENT_VIOLET, ANSI_BRIGHT, BG_PRIMARY, BG_SECONDARY, BG_TERMINAL, BG_TERTIARY,
    BIT_ZERO, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};

static GLASS: AtomicBool = AtomicBool::new(false);

pub fn glass_enabled() -> bool { GLASS.load(Ordering::Relaxed) }
pub fn set_glass(enabled: bool) { GLASS.store(enabled, Ordering::Relaxed); }

static LIGHT: AtomicBool = AtomicBool::new(false);

pub fn mode() -> ThemeMode {
    if LIGHT.load(Ordering::Relaxed) {
        ThemeMode::FrostedIceLight
    } else {
        ThemeMode::NeonMidnightDark
    }
}

pub fn tokens() -> &'static ThemeTokens {
    mode().tokens()
}

pub fn set_mode(mode: ThemeMode) {
    LIGHT.store(mode == ThemeMode::FrostedIceLight, Ordering::Relaxed);
}

/// The active logo, decoded once per theme rather than copied every frame.
pub fn logo_image() -> Arc<Image> {
    static DARK: OnceLock<Arc<Image>> = OnceLock::new();
    static LITE: OnceLock<Arc<Image>> = OnceLock::new();
    let cell = match mode() {
        ThemeMode::NeonMidnightDark => &DARK,
        ThemeMode::FrostedIceLight => &LITE,
    };
    cell.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, tokens().logo.to_vec())))
        .clone()
}

pub fn mark_image() -> Arc<Image> {
    static DARK: OnceLock<Arc<Image>> = OnceLock::new();
    static LIGHT: OnceLock<Arc<Image>> = OnceLock::new();
    let (cache, bytes): (_, &[u8]) = match mode() {
        ThemeMode::NeonMidnightDark => (&DARK, include_bytes!("../assets/logos/ra-mark-dark.png")),
        ThemeMode::FrostedIceLight => (&LIGHT, include_bytes!("../assets/logos/ra-mark-light.png")),
    };
    cache.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))).clone()
}

fn resolve(color: u32) -> u32 {
    // Only Windows and macOS blur the desktop behind the window.
    let blur = glass_enabled() && cfg!(any(target_os = "windows", target_os = "macos"));
    tokens().resolve(color, blur)
}

/// Theme-aware replacement for `gpui::rgb`.
pub fn rgb(color: u32) -> Rgba {
    rgba(resolve(color))
}

/// An opaque palette color with the given alpha applied.
pub fn alpha(color: u32, alpha: u8) -> Rgba {
    rgba((resolve(color) & 0xFFFF_FF00) | u32::from(alpha))
}

/// Translucent "glass" edge used on raised surfaces.
pub fn glass_border() -> Rgba {
    rgba(tokens().glass_border)
}

/// Solid subtle border used between panes.
pub fn border() -> Rgba {
    rgb(BORDER_SUBTLE)
}

/// A soft outer shadow, faint enough not to hide the desktop blur.
pub fn card_shadow() -> Vec<BoxShadow> {
    if !glass_enabled() { return Vec::new(); }
    vec![BoxShadow {
        color: rgba(u32::from(tokens().shadow_alpha)).into(),
        offset: point(px(0.0), px(6.0)),
        blur_radius: px(18.0),
        spread_radius: px(0.0),
    }]
}

pub const TITLEBAR_HEIGHT: f32 = 42.0;
pub const TOOLBAR_HEIGHT: f32 = 0.0;
/// The snippets and file row under the toolbar.
pub const ACTION_BAR_HEIGHT: f32 = 0.0;
pub const SNIPPETS_WIDTH: f32 = 380.0;
pub const CONSOLE_HEIGHT: f32 = 200.0;
pub const INSPECTOR_WIDTH: f32 = 380.0;
/// Space between cards.
pub const GAP: f32 = 8.0;
pub const CARD_RADIUS: f32 = 5.0;
/// The radius of a child that sits inside a card's 1px border. GPUI clips to
/// rectangles only, so edge children must round their own corners.
pub const INNER_RADIUS: f32 = CARD_RADIUS - 1.0;

#[cfg(target_os = "windows")]
pub const FONT_MONO: &str = "Consolas";
#[cfg(target_os = "macos")]
pub const FONT_MONO: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const FONT_MONO: &str = "DejaVu Sans Mono";
