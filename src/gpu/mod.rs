//! The virtual GPU: video modes, palette and pixel decoding over the VRAM
//! window. Nothing in this module depends on GPUI.

pub mod vram;

#[cfg(test)]
mod tests;

pub use vram::{GpuState, VideoMode, VRAM_BASE, VRAM_END, VRAM_SIZE};
