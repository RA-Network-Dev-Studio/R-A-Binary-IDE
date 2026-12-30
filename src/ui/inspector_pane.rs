//! Right-hand hardware inspector: telemetry, registers, RFLAGS, and RAM or
//! stack with the latest memory write highlighted.

use std::ops::Range;

use gpui::{div, prelude::*, px, Context, Div, Entity, FontWeight, SharedString, Window};

use crate::cpu::debugger::{stack_slots, StackSlot};
use crate::cpu::{RegId, Width};
use crate::i18n::TextKey;
use crate::state::{
    IdeState, RegisterFormat, CPU_FLAGS, RAM_VIEWS, RAM_WINDOW, REGISTER_ORDER, STACK_VIEW,
};
use crate::theme::{self, rgb};
use crate::ui::{badge, button, card, dir_row, on_state_click, rim};

const BYTES_PER_ROW: usize = 8;

pub struct InspectorPane {
    state: Entity<IdeState>,
}

impl InspectorPane {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

fn section_header(rtl: bool, title: impl Into<SharedString>) -> Div {
    dir_row(rtl)
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .px_3()
        .bg(rgb(theme::BG_TERTIARY))
        .border_b_1()
        .border_color(theme::border())
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(title.into())
}

/// Formats 32 bits as four space-separated bytes.
fn binary_bytes(value: u32) -> String {
    let [a, b, c, d] = value.to_be_bytes();
    format!("{a:08b} {b:08b} {c:08b} {d:08b}")
}

fn register_cell(name: &'static str, value: u64, modified: bool, format: RegisterFormat) -> Div {
    let color = rgb(if value == 0 {
        theme::TEXT_PRIMARY
    } else {
        theme::ACCENT_ORANGE
    });

    let value_view = match format {
        RegisterFormat::Hex => div().child(format!("0x{value:016X}")),
        // 64 bits do not fit on one line: high half above low half.
        RegisterFormat::Bin => div()
            .flex()
            .flex_col()
            .child(binary_bytes((value >> 32) as u32))
            .child(binary_bytes(value as u32)),
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .py(px(2.0))
        .px_1()
        .rounded_sm()
        // Written by the last instruction.
        .when(modified, |cell| {
            cell.bg(theme::alpha(theme::ACCENT_EMERALD, 0x30))
        })
        .when(format == RegisterFormat::Hex, |cell| cell.w(px(178.0)))
        .when(format == RegisterFormat::Bin, |cell| cell.w_full())
        .child(
            div()
                .flex_none()
                .w(px(30.0))
                .text_color(rgb(theme::ACCENT_CYAN))
                .child(name),
        )
        .child(value_view.text_color(color))
}

/// `changed` marks a flag the last instruction flipped.
fn flag_pill(name: &'static str, set: bool, changed: bool) -> Div {
    let color = if set {
        theme::ACCENT_EMERALD
    } else {
        theme::TEXT_MUTED
    };

    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .rounded_full()
        .border_1()
        .border_color(theme::alpha(color, 0x66))
        .when(changed, |pill| {
            pill.border_2().border_color(rgb(theme::ACCENT_AMBER))
        })
        .bg(theme::alpha(color, if set { 0x30 } else { 0x0A }))
        .text_xs()
        .text_color(rgb(color))
        .child(format!("{name} {}", u8::from(set)))
}

fn was_written(written: &Option<Range<usize>>, address: usize, length: usize) -> bool {
    written
        .as_ref()
        .is_some_and(|w| address < w.end && w.start < address + length)
}

fn highlight(cell: Div) -> Div {
    cell.rounded_sm()
        .bg(theme::alpha(theme::ACCENT_AMBER, 0x55))
        .text_color(rgb(theme::ACCENT_AMBER))
}

fn ram_row(address: usize, bytes: &[u8], written: &Option<Range<usize>>) -> Div {
    let hex = bytes.iter().enumerate().map(|(i, byte)| {
        div()
            .px(px(2.0))
            .when(was_written(written, address + i, 1), highlight)
            .child(format!("{byte:02X}"))
    });
    let ascii = bytes.iter().enumerate().map(|(i, &byte)| {
        let shown = if byte.is_ascii_graphic() || byte == b' ' {
            char::from(byte)
        } else {
            '.'
        };
        div()
            .w(px(7.0))
            .when(was_written(written, address + i, 1), highlight)
            .child(shown.to_string())
    });

    div()
        .flex()
        .flex_none()
        .justify_between()
        .h(px(18.0))
        .px_3()
        .child(
            div()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!("{address:04X}")),
        )
        .child(div().flex().children(hex))
        .child(
            div()
                .flex()
                .text_color(rgb(theme::ACCENT_ORANGE))
                .children(ascii),
        )
}

fn stack_row(slot: &StackSlot, written: &Option<Range<usize>>) -> Div {
    let label = match slot.offset {
        0 => "[RSP]".to_string(),
        offset if offset > 0 => format!("[RSP+{offset}]"),
        offset => format!("[RSP{offset}]"),
    };
    // Slots below RSP are free; they keep whatever was popped.
    let color = if slot.offset < 0 {
        theme::alpha(theme::TEXT_MUTED, 0x90)
    } else {
        theme::alpha(theme::TEXT_PRIMARY, 0xFF)
    };
    let pointer = div()
        .flex_none()
        .w(px(64.0))
        .whitespace_nowrap()
        .when(slot.offset == 0, |cell| {
            cell.child(badge("\u{2190} RSP", theme::ACCENT_EMERALD))
        });

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(20.0))
        .px_3()
        .text_color(color)
        .when(slot.offset == 0, |row| {
            row.bg(theme::alpha(theme::ACCENT_EMERALD, 0x14))
        })
        .child(
            div()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!("{:04X}", slot.address)),
        )
        .child(
            div()
                .px(px(2.0))
                .when(was_written(written, slot.address as usize, 8), highlight)
                .child(format!("0x{:016X}", slot.value)),
        )
        .child(div().w(px(64.0)).child(label))
        .child(pointer)
}

fn telemetry_strip(rtl: bool, step_label: &str, step: u64, rip: u64) -> Div {
    dir_row(rtl)
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(32.0))
        .px_3()
        .border_b_1()
        .border_color(theme::border())
        .child(badge(format!("{step_label} {step}"), theme::ACCENT_CYAN))
        .child(badge(format!("RIP 0x{rip:04X}"), theme::ACCENT_EMERALD))
}

impl Render for InspectorPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let format = state.register_format;
        let regs = &state.cpu.regs;
        let rflags = regs.flags.to_rflags();
        let base = state.ram_view_base;
        let language = state.language;
        let rtl = language.is_rtl();
        let compact = state.python_translator_open;
        let t = |key| crate::i18n::display_text(language, key);

        let registers: Vec<Div> = REGISTER_ORDER
            .iter()
            .map(|&id| {
                register_cell(
                    id.name(Width::Qword, false),
                    regs.get(id),
                    regs.last_modified_regs.contains(&id),
                    format,
                )
            })
            .chain(std::iter::once(register_cell(
                "RIP", regs.rip, false, format,
            )))
            .collect();

        let written = state.cpu.last_modified_addr.clone();
        let previous = state.cpu.previous_flags.to_rflags();
        let ram_rows: Vec<Div> = if base == STACK_VIEW {
            stack_slots(&state.cpu.memory, regs.get(RegId::Rsp))
                .iter()
                .map(|slot| stack_row(slot, &written))
                .collect()
        } else {
            state.cpu.memory.bytes()[base..base + RAM_WINDOW]
                .chunks(BYTES_PER_ROW)
                .enumerate()
                .map(|(row, bytes)| ram_row(base + row * BYTES_PER_ROW, bytes, &written))
                .collect()
        };
        let title = if base == STACK_VIEW {
            t(TextKey::Stack).to_string()
        } else {
            t(TextKey::RamMap).to_string()
        };
        let step = state.cpu.instruction_count;

        let view_buttons = RAM_VIEWS
            .iter()
            .enumerate()
            .map(|(index, &(label, start))| {
                let label = match label {
                    "CODE" => t(TextKey::Code),
                    "DATA" => t(TextKey::Data),
                    "STACK" => t(TextKey::Stack),
                    other => other,
                };
                button(
                    ("ram-view", index),
                    label,
                    theme::ACCENT_CYAN,
                    base == start,
                )
                .on_click(on_state_click(&self.state, move |state| {
                    state.set_ram_view(start)
                }))
            });
        let view_toggle = dir_row(rtl).gap_1().children(view_buttons);

        let format_toggle = div()
            .flex()
            .gap_1()
            .child(
                button(
                    "format-hex",
                    "HEX",
                    theme::ACCENT_CYAN,
                    format == RegisterFormat::Hex,
                )
                .on_click(on_state_click(&self.state, |state| {
                    state.set_register_format(RegisterFormat::Hex)
                })),
            )
            .child(
                button(
                    "format-bin",
                    "BIN",
                    theme::ACCENT_CYAN,
                    format == RegisterFormat::Bin,
                )
                .on_click(on_state_click(&self.state, |state| {
                    state.set_register_format(RegisterFormat::Bin)
                })),
            );

        let register_section = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                section_header(rtl, t(TextKey::Registers))
                    .when(compact, |header| {
                        header.flex_wrap().h_auto().min_h(px(34.0)).py_1()
                    })
                    .child(format_toggle),
            )
            .child(
                div()
                    .id("register-grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_wrap().p_2().children(registers)),
            );

        let flag_strip = dir_row(rtl)
            .flex_none()
            .items_center()
            .gap_2()
            .when(compact, |strip| strip.flex_wrap().gap_1())
            .px_3()
            .py_2()
            .border_t_1()
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::alpha(theme::TEXT_PRIMARY, 0x05))
            .child(
                div()
                    .text_xs()
                    .when(compact, |label| label.w_full())
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(t(TextKey::CpuFlags)),
            )
            .children(CPU_FLAGS.iter().map(|&(name, bit)| {
                let mask = 1 << bit;
                let changed = step > 0 && (rflags ^ previous) & mask != 0;
                flag_pill(name, rflags & mask != 0, changed)
            }));

        let ram_section = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                section_header(rtl, title)
                    .when(compact, |header| {
                        header.flex_wrap().h_auto().min_h(px(34.0)).py_1()
                    })
                    .child(view_toggle),
            )
            .child(
                div()
                    .id("ram-grid")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .overflow_y_scroll()
                    .text_left()
                    .children(ram_rows),
            );

        card()
            .flex_none()
            .w(px(if compact {
                250.0
            } else {
                theme::INSPECTOR_WIDTH
            }))
            .h_full()
            .bg(rgb(theme::BG_SECONDARY))
            .font_family(theme::FONT_MONO)
            .text_size(px(11.0))
            .child(telemetry_strip(rtl, t(TextKey::Step), step, regs.rip))
            .child(register_section)
            .child(flag_strip)
            .child(ram_section)
            .child(rim())
    }
}
