//! Debugger support: the execution history behind Step Back, the record of
//! what an instruction wrote to memory, and the stack view.

use std::collections::VecDeque;
use std::ops::Range;

use super::emulator::{MemoryBus, STACK_TOP};
use super::registers::{CpuFlags, RegisterFile, Width};
use crate::gpu::VideoMode;

/// Number of instructions that can be rewound.
pub const HISTORY_CAPACITY: usize = 512;
/// Accounted heap payload plus conservative per-snapshot overhead.
pub const HISTORY_BYTE_CAPACITY: usize = 8 * 1024 * 1024;
/// Most rows the stack view lists.
const MAX_STACK_ROWS: i128 = 64;
/// Fewest rows the stack view lists, so it does not jump around.
const MIN_STACK_ROWS: i128 = 8;

/// The bytes one memory write replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryWrite {
    pub address: usize,
    pub previous: Vec<u8>,
}

/// The smallest range covering all of `writes`.
pub fn modified_range(writes: &[MemoryWrite]) -> Option<Range<usize>> {
    writes
        .iter()
        .filter_map(|w| {
            w.address
                .checked_add(w.previous.len())
                .map(|end| w.address..end)
        })
        .filter(|range| !range.is_empty())
        .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
}

/// The machine as it was before one instruction. Memory is stored as the bytes
/// that instruction overwrote, so a snapshot stays small.
#[derive(Clone, Debug)]
pub struct CpuSnapshot {
    /// Registers, flags, RIP and the previous instruction's modified set.
    pub regs: RegisterFile,
    pub previous_flags: CpuFlags,
    pub last_modified_addr: Option<Range<usize>>,
    pub instruction_count: u64,
    /// Bytes on the terminal from the program, echoed input included.
    pub output_len: u64,
    pub halted: bool,
    /// The video mode, if the instruction changed it.
    pub video_mode: Option<VideoMode>,
    pub vram_dirty: bool,
    pub vram_write_count: u64,
    /// Input the instruction consumed, to be given back.
    pub stdin_consumed: Vec<u8>,
    pub memory_writes: Vec<MemoryWrite>,
}

/// A ring buffer of the most recent snapshots.
#[derive(Debug, Default)]
pub struct ExecutionHistory {
    snapshots: VecDeque<CpuSnapshot>,
    bytes: usize,
}

impl ExecutionHistory {
    fn size(snapshot: &CpuSnapshot) -> usize {
        std::mem::size_of::<CpuSnapshot>()
            .saturating_add(512)
            .saturating_add(snapshot.stdin_consumed.capacity())
            .saturating_add(
                snapshot
                    .memory_writes
                    .capacity()
                    .saturating_mul(std::mem::size_of::<MemoryWrite>()),
            )
            .saturating_add(snapshot.memory_writes.iter().fold(0usize, |total, write| {
                total.saturating_add(write.previous.capacity())
            }))
    }

    pub fn push(&mut self, snapshot: CpuSnapshot) {
        let size = Self::size(&snapshot);
        if size > HISTORY_BYTE_CAPACITY
            || snapshot.memory_writes.iter().any(|write| {
                write
                    .address
                    .checked_add(write.previous.len())
                    .is_none_or(|end| end > super::emulator::MEMORY_SIZE)
            })
        {
            self.clear();
            return;
        }
        while self.snapshots.len() >= HISTORY_CAPACITY || self.bytes > HISTORY_BYTE_CAPACITY - size
        {
            if let Some(old) = self.snapshots.pop_front() {
                self.bytes -= Self::size(&old);
            } else {
                break;
            }
        }
        self.bytes += size;
        self.snapshots.push_back(snapshot);
    }

    pub fn pop(&mut self) -> Option<CpuSnapshot> {
        let snapshot = self.snapshots.pop_back()?;
        self.bytes -= Self::size(&snapshot);
        Some(snapshot)
    }

    pub fn bytes_used(&self) -> usize {
        self.bytes
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn clear(&mut self) {
        self.snapshots.clear();
        self.bytes = 0;
    }
}

/// One 64-bit slot of the stack view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StackSlot {
    pub address: u64,
    pub value: u64,
    /// Distance from RSP in bytes; negative slots are below the stack.
    pub offset: i64,
}

/// Qword slots aligned to RSP, highest address first: from the top of the
/// stack down to RSP, then a couple of freed slots below it.
pub fn stack_slots(memory: &MemoryBus, rsp: u64) -> Vec<StackSlot> {
    let rsp_wide = i128::from(rsp);
    let top = if rsp <= STACK_TOP {
        i128::from(STACK_TOP)
    } else {
        rsp_wide + 8 * MIN_STACK_ROWS
    };
    let highest = (top - rsp_wide) / 8;
    let lowest = (highest - (MIN_STACK_ROWS - 1)).min(-2);
    let highest = highest.min(lowest + MAX_STACK_ROWS - 1);

    (lowest..=highest)
        .rev()
        .filter_map(|slot| {
            let address = u64::try_from(rsp_wide + slot * 8).ok()?;
            let value = memory.read(address, Width::Qword).ok()?;
            Some(StackSlot {
                address,
                value,
                offset: (slot * 8) as i64,
            })
        })
        .collect()
}
