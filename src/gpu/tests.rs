use super::vram::{frame, palette, pixel};
use super::{VideoMode, VRAM_BASE, VRAM_SIZE};
use crate::cpu::{CpuEmulator, StepOutcome};
use crate::state::{ExecutionStatus, IdeState, Template, MAX_SPEED_BATCH, SPEEDS};

fn vram(cpu: &CpuEmulator) -> &[u8] {
    cpu.memory.slice(VRAM_BASE as u64, VRAM_SIZE).unwrap()
}

fn run(cpu: &mut CpuEmulator, code: &[u8]) {
    cpu.load_program(code).unwrap();
    while cpu.step() == StepOutcome::Executed {}
}

#[test]
fn memory_mapped_pixels_decode() {
    // mov dword [0x8000], 0x44332211 ; mov dword [0x8004], 0xFFCCBBAA ; hlt
    let mut cpu = CpuEmulator::new();
    run(
        &mut cpu,
        &[
            0xC7, 0x04, 0x25, 0x00, 0x80, 0, 0, 0x11, 0x22, 0x33, 0x44, 0xC7, 0x04, 0x25, 0x04,
            0x80, 0, 0, 0xAA, 0xBB, 0xCC, 0xFF, 0xF4,
        ],
    );
    let mode = VideoMode::Rgba64x64;
    assert_eq!(pixel(vram(&cpu), mode, 0, 0), Some([0x11, 0x22, 0x33, 0x44]));
    assert_eq!(pixel(vram(&cpu), mode, 1, 0), Some([0xAA, 0xBB, 0xCC, 0xFF]));
    assert_eq!(pixel(vram(&cpu), mode, 64, 0), None);
    assert!(cpu.gpu.vram_dirty);
    assert_eq!(cpu.gpu.vram_write_count, 2);
}

#[test]
fn modes_cover_exactly_the_vram_window() {
    for mode in [VideoMode::Rgba64x64, VideoMode::Indexed128x128] {
        let last = mode.address(mode.side() - 1, mode.side() - 1).unwrap();
        assert_eq!(last + mode.bytes_per_pixel(), VRAM_BASE + VRAM_SIZE);
    }
    assert_eq!(palette(196), [255, 0, 0]);
    assert_eq!(palette(255), [238, 238, 238]);
}

/// mov eax, 1 ; int 0x10 ; mov ecx, 5 ; mov edx, 3 ; mov eax, 0x0C09 ;
/// int 0x10 ; hlt
const PLOT: &[u8] = &[
    0xB8, 0x01, 0, 0, 0, 0xCD, 0x10, 0xB9, 0x05, 0, 0, 0, 0xBA, 0x03, 0, 0, 0, 0xB8, 0x09, 0x0C,
    0, 0, 0xCD, 0x10, 0xF4,
];

#[test]
fn int10_switches_mode_plots_and_rewinds() {
    let mut cpu = CpuEmulator::new();
    run(&mut cpu, PLOT);
    let address = 0x8000 + 3 * 128 + 5;
    assert_eq!(cpu.gpu.mode, VideoMode::Indexed128x128);
    assert_eq!(cpu.memory.bytes()[address], 9);
    assert_eq!(
        pixel(vram(&cpu), cpu.gpu.mode, 5, 3),
        Some([255, 0, 0, 255])
    );
    assert_eq!(cpu.gpu.vram_write_count, 2);

    assert!(cpu.step_back()); // hlt
    assert!(cpu.step_back()); // plot
    assert_eq!(cpu.memory.bytes()[address], 0);
    assert_eq!(cpu.gpu.vram_write_count, 1);
    while cpu.step_back() {}
    assert_eq!(cpu.gpu.mode, VideoMode::Rgba64x64);
    assert!(!cpu.gpu.vram_dirty);
}

#[test]
fn int10_clears_the_screen_in_rgba_and_step_back_restores_it() {
    // mov ebx, 0x102030FF ; mov eax, 0x0600 ; int 0x10 ; hlt
    let mut cpu = CpuEmulator::new();
    run(
        &mut cpu,
        &[0xBB, 0xFF, 0x30, 0x20, 0x10, 0xB8, 0x00, 0x06, 0, 0, 0xCD, 0x10, 0xF4],
    );
    assert!(vram(&cpu).chunks(4).all(|p| p == [0x10, 0x20, 0x30, 0xFF]));
    cpu.step_back();
    cpu.step_back();
    assert!(vram(&cpu).iter().all(|&b| b == 0));
}

fn finish(state: &mut IdeState) {
    for _ in 0..1000 {
        if !state.tick(MAX_SPEED_BATCH) {
            return;
        }
    }
    panic!("still running");
}

#[test]
fn pixel_gradient_opens_the_display_and_draws() {
    let mut state = IdeState::new();
    state.load_template(Template::PixelGradient);
    assert_eq!(state.execution_speed_ms, SPEEDS[2].1);
    state.run();
    finish(&mut state);
    assert_eq!(state.status, ExecutionStatus::Halted);
    assert!(state.vram_window_open);
    let mut colors = frame(vram(&state.cpu), state.cpu.gpu.mode);
    assert_eq!(colors[0], 0x0000FF);
    assert_eq!(colors[64 * 64 - 1], 0xFCFC03);
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 64 * 64);
    // Leaving the template gives the old speed back.
    state.load_template(Template::EmptyBinary);
    assert_eq!(state.execution_speed_ms, SPEEDS[0].1);
}

#[test]
fn a_dismissed_display_stays_closed_until_the_next_run() {
    let mut state = IdeState::new();
    state.load_template(Template::PixelGradient);
    state.run();
    state.tick(20);
    assert!(state.vram_window_open);
    state.toggle_vram();
    finish(&mut state);
    assert!(!state.vram_window_open);
    state.run();
    state.tick(20);
    assert!(state.vram_window_open);
}
