//! Pure-Rust x86-64 virtual CPU: register file, decoder/disassembler and
//! execution engine. Nothing in this module depends on GPUI or on C libraries.

pub mod debugger;
pub mod disassembler;
pub mod emulator;
pub mod registers;

#[cfg(test)]
mod tests;

pub use disassembler::disassemble_line;
pub use emulator::{CpuEmulator, CpuFault, StepOutcome, SyscallEvent};
pub use registers::{RegId, Width};
