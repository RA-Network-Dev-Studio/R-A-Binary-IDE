//! VRAM is ordinary RAM at 0x8000..=0xBFFF; this module says how to read it.

/// First byte of the framebuffer.
pub const VRAM_BASE: usize = 0x8000;
pub const VRAM_SIZE: usize = 0x4000;
/// One past the last byte.
pub const VRAM_END: usize = VRAM_BASE + VRAM_SIZE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoMode {
    /// 64 x 64, four bytes per pixel: R, G, B, A.
    #[default]
    Rgba64x64,
    /// 128 x 128, one palette index per pixel.
    Indexed128x128,
}

impl VideoMode {
    /// Width and height in pixels.
    pub fn side(self) -> usize {
        match self {
            Self::Rgba64x64 => 64,
            Self::Indexed128x128 => 128,
        }
    }

    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba64x64 => 4,
            Self::Indexed128x128 => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgba64x64 => "64x64 RGBA",
            Self::Indexed128x128 => "128x128 INDEXED",
        }
    }

    /// The address of the first byte of pixel (x, y), if it is on screen.
    pub fn address(self, x: usize, y: usize) -> Option<usize> {
        let side = self.side();
        if x >= side || y >= side {
            return None;
        }
        let width = self.bytes_per_pixel();
        let offset = y.checked_mul(side)?.checked_add(x)?.checked_mul(width)?;
        let address = VRAM_BASE.checked_add(offset)?;
        (address.checked_add(width)? <= VRAM_END).then_some(address)
    }
}

/// The xterm 256-color palette: 16 system colors, a 6x6x6 cube and 24 grays.
pub fn palette(index: u8) -> [u8; 3] {
    const SYSTEM: [u32; 16] = [
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080,
        0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
    ];
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => {
            let [_, r, g, b] = SYSTEM[usize::from(index)].to_be_bytes();
            [r, g, b]
        }
        16..=231 => {
            let cube = usize::from(index - 16);
            [LEVELS[cube / 36], LEVELS[cube / 6 % 6], LEVELS[cube % 6]]
        }
        232..=255 => [8 + 10 * (index - 232); 3],
    }
}

/// The color of pixel (x, y) as [R, G, B, A]. `vram` is the whole window.
pub fn pixel(vram: &[u8], mode: VideoMode, x: usize, y: usize) -> Option<[u8; 4]> {
    let offset = mode.address(x, y)? - VRAM_BASE;
    match mode {
        VideoMode::Rgba64x64 => {
            let bytes = vram.get(offset..offset.checked_add(4)?)?;
            Some([bytes[0], bytes[1], bytes[2], bytes[3]])
        }
        VideoMode::Indexed128x128 => {
            let [r, g, b] = palette(*vram.get(offset)?);
            Some([r, g, b, 0xFF])
        }
    }
}

/// The 0xRRGGBB shown for a pixel: alpha is blended over a black screen.
pub fn display_color([r, g, b, a]: [u8; 4]) -> u32 {
    let blend = |channel: u8| u32::from(channel) * u32::from(a) / 255;
    (blend(r) << 16) | (blend(g) << 8) | blend(b)
}

/// The whole screen as display colors, row by row.
pub fn frame(vram: &[u8], mode: VideoMode) -> Vec<u32> {
    let side = mode.side();
    (0..side * side)
        .map(|i| pixel(vram, mode, i % side, i / side).map_or(0, display_color))
        .collect()
}

/// The GPU registers. Pixel data itself lives in the machine's RAM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuState {
    pub mode: VideoMode,
    /// The mode chosen by the user, which a reset returns to.
    boot_mode: VideoMode,
    /// VRAM has been written since the program was loaded.
    pub vram_dirty: bool,
    /// Instructions that wrote VRAM since the program was loaded.
    pub vram_write_count: u64,
}

impl GpuState {
    pub fn reset(&mut self) {
        self.mode = self.boot_mode;
        self.vram_dirty = false;
        self.vram_write_count = 0;
    }

    /// The mode switcher. VRAM is reinterpreted, not cleared.
    pub fn select_mode(&mut self, mode: VideoMode) {
        self.mode = mode;
        self.boot_mode = mode;
    }

    pub fn note_write(&mut self) {
        self.vram_dirty = true;
        self.vram_write_count += 1;
    }
}
