//! Color tokens for both Liquid Glass themes. Independent of GPUI so that the
//! unit tests can cover it; `theme.rs` turns these values into GPUI colors.

pub const BG_PRIMARY: u32 = 0x0D1117;
pub const BG_SECONDARY: u32 = 0x161B22;
pub const BG_TERTIARY: u32 = 0x1C2128;
pub const BG_TERMINAL: u32 = 0x090C10;
pub const BORDER_SUBTLE: u32 = 0x30363D;

pub const ACCENT_CYAN: u32 = 0x38BDF8;
pub const ACCENT_ORANGE: u32 = 0xFB923C;
pub const ACCENT_EMERALD: u32 = 0x34D399;
pub const ACCENT_ROSE: u32 = 0xF87171;
pub const ACCENT_AMBER: u32 = 0xFBBF24;
pub const ACCENT_BLUE: u32 = 0x60A5FA;
pub const ACCENT_VIOLET: u32 = 0xA78BFA;

/// ANSI colors 90-97, in code order.
pub const ANSI_BRIGHT: [u32; 8] = [
    0x94A3B8, 0xFCA5A5, 0x6EE7B7, 0xFDE68A, 0x93C5FD, 0xC4B5FD, 0x7DD3FC, 0xFFFFFF,
];

pub const TEXT_PRIMARY: u32 = 0xF0F6FC;
pub const TEXT_MUTED: u32 = 0x8B949E;
/// Color of a `0` bit in the editor.
pub const BIT_ZERO: u32 = 0x64748B;

const LOGO_DARK: &[u8] = include_bytes!("../assets/logos/ra-logo-dark.png");
const LOGO_LIGHT: &[u8] = include_bytes!("../assets/logos/ra-logo-light.png");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    NeonMidnightDark,
    FrostedIceLight,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::NeonMidnightDark => Self::FrostedIceLight,
            Self::FrostedIceLight => Self::NeonMidnightDark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NeonMidnightDark => "Neon Midnight",
            Self::FrostedIceLight => "Frosted Ice",
        }
    }

    pub fn tokens(self) -> &'static ThemeTokens {
        match self {
            Self::NeonMidnightDark => &NEON_MIDNIGHT_DARK,
            Self::FrostedIceLight => &FROSTED_ICE_LIGHT,
        }
    }
}

/// One theme's colors, as RRGGBBAA unless noted.
#[derive(Debug, PartialEq, Eq)]
pub struct ThemeTokens {
    pub bg_primary: u32,
    pub bg_secondary: u32,
    pub bg_tertiary: u32,
    pub bg_terminal: u32,
    /// Nearly opaque, for surfaces that float over other text.
    pub overlay: u32,
    pub border: u32,
    pub glass_border: u32,
    /// The 1px specular highlight along the top of a card.
    pub rim: u32,
    /// Upper bound for the alpha of any outer shadow.
    pub shadow_alpha: u8,
    pub cyan: u32,
    pub violet: u32,
    pub emerald: u32,
    pub rose: u32,
    pub amber: u32,
    pub text: u32,
    pub muted: u32,
    pub bit_zero: u32,
    pub logo_file: &'static str,
    pub logo: &'static [u8],
}

pub const NEON_MIDNIGHT_DARK: ThemeTokens = ThemeTokens {
    bg_primary: 0x15213178,
    bg_secondary: 0x0F19278C,
    bg_tertiary: 0x1B2B4066,
    bg_terminal: 0x0A121D73,
    overlay: 0x0F1927F2,
    border: 0xFFFFFF28,
    glass_border: 0xFFFFFF1F,
    rim: 0xFFFFFF28,
    shadow_alpha: 0x28,
    cyan: 0x00E5FFFF,
    violet: 0x6366F1FF,
    emerald: 0x34D399FF,
    rose: 0xFF4D6DFF,
    amber: 0xFBBF24FF,
    text: 0xF1F5F9FF,
    muted: 0x8EA3BEFF,
    bit_zero: 0x8EA3BEFF,
    logo_file: "ra-logo-dark.png",
    logo: LOGO_DARK,
};

pub const FROSTED_ICE_LIGHT: ThemeTokens = ThemeTokens {
    bg_primary: 0xF3F4F485,
    bg_secondary: 0xFFFFFF99,
    bg_tertiary: 0xFFFFFF7A,
    bg_terminal: 0xE2E8F073,
    overlay: 0xF8FAFCF2,
    border: 0xCBD5E1CC,
    glass_border: 0xCBD5E1CC,
    rim: 0xFFFFFFE6,
    shadow_alpha: 0x14,
    cyan: 0x0284C7FF,
    violet: 0x4F46E5FF,
    emerald: 0x047857FF,
    rose: 0xDC2626FF,
    amber: 0xD97706FF,
    text: 0x152131FF,
    muted: 0x475569FF,
    bit_zero: 0x64748BFF,
    logo_file: "ra-logo-light.png",
    logo: LOGO_LIGHT,
};

/// The colors of the virtual GPU window's chrome. Framebuffer pixels are not
/// themed: they are what the program drew.
#[derive(Debug, PartialEq, Eq)]
pub struct VramTokens {
    pub panel: u32,
    pub floating_panel: u32,
    pub border: u32,
    pub title: u32,
    pub footer: u32,
    pub marker: u32,
}

impl ThemeTokens {
    pub fn vram(&self) -> VramTokens {
        VramTokens {
            panel: self.bg_secondary,
            floating_panel: self.overlay,
            border: self.glass_border,
            title: self.text,
            footer: self.muted,
            // The screen stays black in both themes, so the marker stays light.
            marker: 0xFFFFFFFF,
        }
    }

    /// Maps a palette constant to this theme's color. `blur` says whether the
    /// platform blurs the desktop; without it the window background is opaque.
    pub fn resolve(&self, color: u32, blur: bool) -> u32 {
        let opaque = |c: u32| (c << 8) | 0xFF;
        let light = self.logo_file == FROSTED_ICE_LIGHT.logo_file;
        match color {
            BG_PRIMARY if blur => self.bg_primary,
            BG_PRIMARY => self.bg_primary | 0xFF,
            BG_SECONDARY => self.bg_secondary,
            BG_TERTIARY => self.bg_tertiary,
            BG_TERMINAL => self.bg_terminal,
            BORDER_SUBTLE => self.border,
            ACCENT_CYAN => self.cyan,
            ACCENT_VIOLET | ACCENT_BLUE => self.violet,
            ACCENT_EMERALD => self.emerald,
            ACCENT_ROSE => self.rose,
            ACCENT_AMBER | ACCENT_ORANGE => self.amber,
            TEXT_PRIMARY => self.text,
            TEXT_MUTED => self.muted,
            BIT_ZERO => self.bit_zero,
            // Terminal ANSI colors are darkened to stay readable on ice.
            other if light => opaque((other >> 1) & 0x7F7F7F),
            other => opaque(other),
        }
    }
}
