//! The virtual machine: 64 KiB of RAM and an interpreter for the decoded
//! instructions, with a minimal Linux syscall layer.

use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::ops::Range;

use crate::gpu::{GpuState, VideoMode, VRAM_END};

use super::debugger::{modified_range, CpuSnapshot, ExecutionHistory, MemoryWrite};
use super::disassembler::{
    decode, Condition, DecodeError, DecodedInstruction, Mnemonic, Operand, MAX_INSTRUCTION_LEN,
};
use super::registers::{CpuFlags, RegId, RegisterFile, Width};

pub const MEMORY_SIZE: usize = 0x10000;
pub const MAX_STDIN_BYTES: usize = MEMORY_SIZE;
/// Code and data live in 0x0000..0x8000.
pub const CODE_LIMIT: usize = 0x8000;
pub use crate::gpu::VRAM_BASE;
pub const STACK_TOP: u64 = 0xFFF0;

const EBADF: u64 = -9i64 as u64;
const EFAULT: u64 = -14i64 as u64;
const ENOSYS: u64 = -38i64 as u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CpuFault {
    MemoryOutOfBounds { address: u64, size: usize },
    InvalidOpcode { rip: u64, byte: u8 },
    DivideError { rip: u64 },
    DivideByZero { rip: u64 },
    UnsupportedInterrupt { vector: u8 },
    ProgramTooLarge { size: usize },
}

impl fmt::Display for CpuFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::MemoryOutOfBounds { address, size } => {
                write!(f, "{size}-byte access out of bounds at {address:#x}")
            }
            Self::InvalidOpcode { rip, byte } => {
                write!(f, "invalid or unsupported opcode {byte:#04x} at {rip:#06x}")
            }
            Self::DivideError { rip } => write!(f, "divide overflow (#DE) at {rip:#06x}"),
            Self::DivideByZero { rip } => write!(f, "divide by zero (#DE) at {rip:#06x}"),
            Self::UnsupportedInterrupt { vector } => {
                write!(f, "unsupported interrupt {vector:#04x}")
            }
            Self::ProgramTooLarge { size } => {
                write!(f, "program is {size} bytes, the limit is {CODE_LIMIT}")
            }
        }
    }
}

impl std::error::Error for CpuFault {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyscallEvent {
    /// Bytes written to stdout or stderr.
    Write {
        fd: u64,
        data: Vec<u8>,
    },
    /// Input taken from STDIN. `echo` says whether it belongs on screen.
    Read {
        data: Vec<u8>,
        echo: bool,
    },
    Exit {
        code: u64,
    },
    /// Unsupported number or bad arguments; RAX holds the negative errno.
    Failed {
        number: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    Executed,
    Syscall(SyscallEvent),
    Halted,
    BreakpointHit,
    /// The next instruction needs keyboard input. Nothing has been executed.
    WaitingForStdin {
        buf_addr: u64,
        max_len: usize,
    },
    Fault(CpuFault),
}

/// Little-endian, bounds-checked RAM.
#[derive(Clone)]
pub struct MemoryBus {
    ram: Vec<u8>,
    /// What the current instruction has overwritten.
    journal: Vec<MemoryWrite>,
}

impl MemoryBus {
    fn new() -> Self {
        Self {
            ram: vec![0; MEMORY_SIZE],
            journal: Vec::new(),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.ram
    }

    fn range(address: u64, size: usize) -> Result<std::ops::Range<usize>, CpuFault> {
        match usize::try_from(address) {
            Ok(start) if start < MEMORY_SIZE && size <= MEMORY_SIZE - start => {
                Ok(start..start + size)
            }
            _ => Err(CpuFault::MemoryOutOfBounds { address, size }),
        }
    }

    pub fn slice(&self, address: u64, size: usize) -> Result<&[u8], CpuFault> {
        Ok(&self.ram[Self::range(address, size)?])
    }

    pub fn read(&self, address: u64, width: Width) -> Result<u64, CpuFault> {
        let bytes = self.slice(address, width.bytes())?;
        Ok(bytes
            .iter()
            .rev()
            .fold(0, |value, &byte| (value << 8) | u64::from(byte)))
    }

    pub fn write(&mut self, address: u64, width: Width, value: u64) -> Result<(), CpuFault> {
        let range = Self::range(address, width.bytes())?;
        let length = range.len();
        self.record(range.clone());
        self.ram[range].copy_from_slice(&value.to_le_bytes()[..length]);
        Ok(())
    }

    /// Repeats `pattern` over the whole of VRAM as one journalled write.
    fn fill_vram(&mut self, pattern: &[u8]) {
        self.record(VRAM_BASE..VRAM_END);
        for (byte, &value) in self.ram[VRAM_BASE..VRAM_END]
            .iter_mut()
            .zip(pattern.iter().cycle())
        {
            *byte = value;
        }
    }

    fn record(&mut self, range: Range<usize>) {
        self.journal.push(MemoryWrite {
            address: range.start,
            previous: self.ram[range].to_vec(),
        });
    }
}

pub struct CpuEmulator {
    pub regs: RegisterFile,
    pub memory: MemoryBus,
    pub gpu: GpuState,
    /// The current instruction used INT 0x10.
    video_trap: bool,
    /// The video mode the current instruction replaced.
    replaced_mode: Option<VideoMode>,
    /// Instruction addresses to stop in front of.
    pub breakpoints: HashSet<u64>,
    /// Submitted input that the program has not read yet.
    stdin: VecDeque<u8>,
    program_len: usize,
    halted: bool,
    fault: Option<CpuFault>,
    /// The breakpoint already reported, so the next step gets past it.
    pass_breakpoint: Option<u64>,
    /// Instructions executed since the program was loaded: the STEP counter.
    pub instruction_count: u64,
    /// RAM written by the most recent instruction.
    pub last_modified_addr: Option<Range<usize>>,
    /// Flags as they were before the most recent instruction.
    pub previous_flags: CpuFlags,
    /// Bytes put on the terminal since the program was loaded: stdout, stderr
    /// and echoed input.
    pub output_len: u64,
    pub history: ExecutionHistory,
    stdin_consumed: Vec<u8>,
}

impl Default for CpuEmulator {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuEmulator {
    pub fn new() -> Self {
        let mut cpu = Self {
            regs: RegisterFile::default(),
            memory: MemoryBus::new(),
            gpu: GpuState::default(),
            video_trap: false,
            replaced_mode: None,
            breakpoints: HashSet::new(),
            stdin: VecDeque::new(),
            program_len: 0,
            halted: false,
            fault: None,
            pass_breakpoint: None,
            instruction_count: 0,
            last_modified_addr: None,
            previous_flags: CpuFlags::default(),
            output_len: 0,
            history: ExecutionHistory::default(),
            stdin_consumed: Vec::new(),
        };
        cpu.reset();
        cpu
    }

    fn reset(&mut self) {
        self.regs = RegisterFile::default();
        self.regs.write(RegId::Rsp, Width::Qword, false, STACK_TOP);
        self.regs.last_modified_regs.clear();
        self.memory = MemoryBus::new();
        self.gpu.reset();
        self.program_len = 0;
        self.halted = false;
        self.fault = None;
        self.pass_breakpoint = None;
        self.instruction_count = 0;
        self.last_modified_addr = None;
        self.previous_flags = CpuFlags::default();
        self.output_len = 0;
        self.history.clear();
        self.stdin_consumed.clear();
    }

    /// Resets the machine and loads `bytes` at address 0.
    pub fn load_program(&mut self, bytes: &[u8]) -> Result<(), CpuFault> {
        self.reset();
        self.patch_program(bytes)
    }

    /// Replaces the program bytes without touching registers or other memory.
    pub fn patch_program(&mut self, bytes: &[u8]) -> Result<(), CpuFault> {
        if bytes.len() > CODE_LIMIT {
            return Err(CpuFault::ProgramTooLarge { size: bytes.len() });
        }
        let old_len = self.program_len;
        // Rewinding across a change of code would mix two programs.
        if self.memory.ram[..old_len] != *bytes {
            self.history.clear();
        }
        self.memory.ram[..bytes.len()].copy_from_slice(bytes);
        if old_len > bytes.len() {
            self.memory.ram[bytes.len()..old_len].fill(0);
        }
        self.program_len = bytes.len();
        Ok(())
    }

    /// True after HLT, sys_exit, a fault, or running off the end of the program.
    pub fn is_finished(&self) -> bool {
        self.halted || self.fault.is_some() || self.regs.rip == self.program_len as u64
    }

    /// Lets the next step execute an instruction that has a breakpoint.
    pub fn resume_from_breakpoint(&mut self) {
        self.pass_breakpoint = Some(self.regs.rip);
    }

    /// Decodes the instruction at RIP without executing it.
    pub fn peek(&self) -> Result<DecodedInstruction, CpuFault> {
        let rip = self.regs.rip;
        let first = self.memory.read(rip, Width::Byte)? as u8;
        let available = (MEMORY_SIZE - rip as usize).min(MAX_INSTRUCTION_LEN);
        decode(self.memory.slice(rip, available)?, rip).map_err(|error| match error {
            DecodeError::Unknown => CpuFault::InvalidOpcode { rip, byte: first },
            DecodeError::Truncated => CpuFault::MemoryOutOfBounds {
                address: rip,
                size: available + 1,
            },
        })
    }

    /// Executes one instruction. A faulting instruction leaves RIP on itself.
    pub fn step(&mut self) -> StepOutcome {
        if let Some(fault) = &self.fault {
            return StepOutcome::Fault(fault.clone());
        }
        if self.is_finished() {
            self.halted = true;
            return StepOutcome::Halted;
        }
        let rip = self.regs.rip;
        if self.breakpoints.contains(&rip) && self.pass_breakpoint != Some(rip) {
            self.pass_breakpoint = Some(rip);
            return StepOutcome::BreakpointHit;
        }
        self.pass_breakpoint = None;
        if let Some((buf_addr, max_len)) = self.input_wait() {
            // The retry must not stop on this instruction's breakpoint again.
            self.pass_breakpoint = Some(rip);
            return StepOutcome::WaitingForStdin { buf_addr, max_len };
        }
        let mut snapshot = self.snapshot();
        self.regs.last_modified_regs.clear();
        self.memory.journal.clear();
        self.stdin_consumed.clear();
        self.video_trap = false;
        self.replaced_mode = None;

        match self
            .peek()
            .and_then(|instruction| self.execute(&instruction))
        {
            Ok(outcome) => {
                snapshot.memory_writes = std::mem::take(&mut self.memory.journal);
                snapshot.stdin_consumed = std::mem::take(&mut self.stdin_consumed);
                self.last_modified_addr = modified_range(&snapshot.memory_writes);
                snapshot.video_mode = self.replaced_mode.take();
                let wrote_vram = snapshot.memory_writes.iter().any(|write| {
                    write.address < VRAM_END && write.address + write.previous.len() > VRAM_BASE
                });
                if wrote_vram || self.video_trap {
                    self.gpu.note_write();
                }
                self.previous_flags = snapshot.regs.flags;
                self.instruction_count = self.instruction_count.saturating_add(1);
                self.history.push(snapshot);
                outcome
            }
            Err(fault) => {
                for write in self.memory.journal.iter().rev() {
                    if let Ok(range) = MemoryBus::range(write.address as u64, write.previous.len())
                    {
                        self.memory.ram[range].copy_from_slice(&write.previous);
                    }
                }
                self.memory.journal.clear();
                for byte in self.stdin_consumed.drain(..).rev() {
                    self.stdin.push_front(byte);
                }
                self.regs = snapshot.regs;
                self.output_len = snapshot.output_len;
                self.gpu.mode = snapshot.video_mode.unwrap_or(self.gpu.mode);
                self.last_modified_addr = None;
                self.fault = Some(fault.clone());
                StepOutcome::Fault(fault)
            }
        }
    }

    /// The buffer the instruction at RIP would wait for input on, if it is a
    /// keyboard read and there is nothing to give it.
    fn input_wait(&self) -> Option<(u64, usize)> {
        // A decoding fault is reported by the normal path.
        let ins = self.peek().ok()?;
        let empty = self.stdin.is_empty();
        match ins.mnemonic {
            Mnemonic::Syscall => {
                let address = self.regs.get(RegId::Rsi);
                let count = usize::try_from(self.regs.get(RegId::Rdx)).unwrap_or(usize::MAX);
                let reads_stdin = self.regs.get(RegId::Rax) == 0 && self.regs.get(RegId::Rdi) == 0;
                (reads_stdin && empty && count > 0 && MemoryBus::range(address, count).is_ok())
                    .then_some((address, count))
            }
            Mnemonic::Int => {
                let Some(&Operand::Imm { value, .. }) = ins.operands.first() else {
                    return None;
                };
                match (value, self.ah()) {
                    (0x16, 0x00 | 0x10) | (0x21, 0x01 | 0x07 | 0x08) => empty.then_some((0, 1)),
                    (0x21, 0x0A) => {
                        let address = self.regs.read(RegId::Rdx, Width::Word, false);
                        let max = self.memory.read(address, Width::Byte).ok()?;
                        (max > 0
                            && MemoryBus::range(address, max as usize + 2).is_ok()
                            && !self.stdin.contains(&b'\n'))
                        .then_some((address, max as usize))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Queues keyboard input for the program.
    pub fn push_input(&mut self, bytes: &[u8]) {
        let available = MAX_STDIN_BYTES.saturating_sub(self.stdin.len());
        self.stdin.extend(bytes.iter().take(available).copied());
    }

    pub fn clear_input(&mut self) {
        self.stdin.clear();
    }
    pub fn queued_input_len(&self) -> usize {
        self.stdin.len()
    }

    /// Stops the program, as Ctrl+C does.
    pub fn abort(&mut self) {
        self.halted = true;
    }

    fn ah(&self) -> u64 {
        self.regs.read(RegId::Rax, Width::Byte, true)
    }

    fn set_al(&mut self, value: u8) {
        self.regs
            .write(RegId::Rax, Width::Byte, false, u64::from(value));
    }

    /// Takes one key from the queue for an interrupt. Enter reads as CR.
    fn take_key(&mut self, echo: bool) -> (u8, SyscallEvent) {
        let byte = self.stdin.pop_front().unwrap_or(0);
        self.stdin_consumed.push(byte);
        if echo {
            self.output_len = self.output_len.saturating_add(1);
        }
        let key = if byte == b'\n' { b'\r' } else { byte };
        (
            key,
            SyscallEvent::Read {
                data: vec![byte],
                echo,
            },
        )
    }

    /// INT 0x16: BIOS keyboard services.
    fn bios_keyboard(&mut self) -> Result<StepOutcome, CpuFault> {
        match self.ah() {
            0x00 | 0x10 => {
                let (key, event) = self.take_key(false);
                // AH is the scan code, which is not emulated.
                self.regs
                    .write(RegId::Rax, Width::Word, false, u64::from(key));
                Ok(StepOutcome::Syscall(event))
            }
            // Status check: ZF set means no key. The key stays queued.
            0x01 | 0x11 => {
                let next = self.stdin.front().copied();
                self.regs.flags.zf = next.is_none();
                if let Some(byte) = next {
                    let key = if byte == b'\n' { b'\r' } else { byte };
                    self.regs
                        .write(RegId::Rax, Width::Word, false, u64::from(key));
                }
                Ok(StepOutcome::Executed)
            }
            _ => Err(CpuFault::UnsupportedInterrupt { vector: 0x16 }),
        }
    }

    /// INT 0x21: the DOS keyboard functions.
    fn dos_input(&mut self) -> Result<StepOutcome, CpuFault> {
        match self.ah() {
            function @ (0x01 | 0x07 | 0x08) => {
                let (key, event) = self.take_key(function == 0x01);
                self.set_al(key);
                Ok(StepOutcome::Syscall(event))
            }
            // Buffered line input: DS:DX holds the capacity, then the count,
            // then the characters and a CR.
            0x0A => {
                let buffer = self.regs.read(RegId::Rdx, Width::Word, false);
                let max = self.memory.read(buffer, Width::Byte)? as usize;
                if max == 0 {
                    return Ok(StepOutcome::Executed);
                }
                MemoryBus::range(buffer, max + 2)?;
                let length = self
                    .stdin
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(self.stdin.len(), |at| at + 1);
                let line: Vec<u8> = self.stdin.drain(..length).collect();
                self.stdin_consumed.extend_from_slice(&line);
                let chars = line.strip_suffix(&b"\n"[..]).unwrap_or(&line);
                let chars = &chars[..chars.len().min(max - 1)];
                self.memory
                    .write(buffer + 1, Width::Byte, chars.len() as u64)?;
                for (offset, &byte) in (buffer + 2..).zip(chars.iter().chain(b"\r")) {
                    self.memory.write(offset, Width::Byte, u64::from(byte))?;
                }
                self.output_len = self.output_len.saturating_add(line.len() as u64);
                Ok(StepOutcome::Syscall(SyscallEvent::Read {
                    data: line,
                    echo: true,
                }))
            }
            _ => Err(CpuFault::UnsupportedInterrupt { vector: 0x21 }),
        }
    }

    /// Blanks the screen from outside the program. Older snapshots would bring
    /// back parts of the picture, so the history is dropped.
    pub fn clear_vram(&mut self) {
        self.memory.ram[VRAM_BASE..VRAM_END].fill(0);
        self.history.clear();
    }

    /// The fill color for INT 0x10: AL in indexed mode, EBX = 0xRRGGBBAA in
    /// RGBA mode.
    fn video_color(&self) -> Vec<u8> {
        match self.gpu.mode {
            VideoMode::Rgba64x64 => {
                let ebx = self.regs.read(RegId::Rbx, Width::Dword, false) as u32;
                ebx.to_be_bytes().to_vec()
            }
            VideoMode::Indexed128x128 => {
                vec![self.regs.read(RegId::Rax, Width::Byte, false) as u8]
            }
        }
    }

    /// INT 0x10: set mode (AH=00), clear (AH=06), plot (AH=0C).
    fn video_services(&mut self) -> Result<StepOutcome, CpuFault> {
        let unsupported = CpuFault::UnsupportedInterrupt { vector: 0x10 };
        match self.ah() {
            0x00 => {
                let mode = match self.regs.read(RegId::Rax, Width::Byte, false) {
                    0 => VideoMode::Rgba64x64,
                    1 => VideoMode::Indexed128x128,
                    _ => return Err(unsupported),
                };
                self.replaced_mode = Some(self.gpu.mode);
                self.gpu.mode = mode;
                self.memory.fill_vram(&[0]);
            }
            0x06 => {
                let color = self.video_color();
                self.memory.fill_vram(&color);
            }
            0x0C => {
                let x = self.regs.read(RegId::Rcx, Width::Word, false) as usize;
                let y = self.regs.read(RegId::Rdx, Width::Word, false) as usize;
                // As in the BIOS, plotting off screen does nothing.
                let Some(address) = self.gpu.mode.address(x, y) else {
                    return Ok(StepOutcome::Executed);
                };
                for (at, byte) in (address as u64..).zip(self.video_color()) {
                    self.memory.write(at, Width::Byte, u64::from(byte))?;
                }
            }
            _ => return Err(unsupported),
        }
        self.video_trap = true;
        Ok(StepOutcome::Executed)
    }

    fn snapshot(&self) -> CpuSnapshot {
        CpuSnapshot {
            regs: self.regs.clone(),
            previous_flags: self.previous_flags,
            last_modified_addr: self.last_modified_addr.clone(),
            instruction_count: self.instruction_count,
            output_len: self.output_len,
            halted: self.halted,
            video_mode: None,
            vram_dirty: self.gpu.vram_dirty,
            vram_write_count: self.gpu.vram_write_count,
            stdin_consumed: Vec::new(),
            memory_writes: Vec::new(),
        }
    }

    /// Undoes the most recent instruction. Returns false if there is none left
    /// in the history.
    pub fn step_back(&mut self) -> bool {
        let Some(snapshot) = self.history.pop() else {
            return false;
        };
        for write in snapshot.memory_writes.iter().rev() {
            if let Ok(range) = MemoryBus::range(write.address as u64, write.previous.len()) {
                self.memory.ram[range].copy_from_slice(&write.previous);
            }
        }
        self.stdin
            .truncate(MAX_STDIN_BYTES.saturating_sub(snapshot.stdin_consumed.len()));
        for &byte in snapshot.stdin_consumed.iter().take(MAX_STDIN_BYTES).rev() {
            self.stdin.push_front(byte);
        }
        self.regs = snapshot.regs;
        self.previous_flags = snapshot.previous_flags;
        self.last_modified_addr = snapshot.last_modified_addr;
        self.instruction_count = snapshot.instruction_count;
        self.output_len = snapshot.output_len;
        self.halted = snapshot.halted;
        if let Some(mode) = snapshot.video_mode {
            self.gpu.mode = mode;
        }
        self.gpu.vram_dirty = snapshot.vram_dirty;
        self.gpu.vram_write_count = snapshot.vram_write_count;
        self.fault = None;
        self.pass_breakpoint = None;
        true
    }

    // ----- operand access -----

    fn address(&self, operand: &Operand, next: u64) -> u64 {
        let Operand::Mem(mem) = operand else {
            return 0;
        };
        let base = mem.base.map_or(0, |r| self.regs.get(r));
        let index = mem
            .index
            .map_or(0, |(r, s)| self.regs.get(r).wrapping_mul(u64::from(s)));
        let rip = if mem.rip_relative { next } else { 0 };
        base.wrapping_add(index)
            .wrapping_add(rip)
            .wrapping_add(mem.disp as u64)
    }

    fn load(&self, operand: &Operand, next: u64) -> Result<u64, CpuFault> {
        Ok(match *operand {
            Operand::Reg(r) => self.regs.read(r.id, r.width, r.high),
            Operand::Mem(mem) => self.memory.read(self.address(operand, next), mem.width)?,
            Operand::Imm { value, .. } => value,
            Operand::Rel(offset) => next.wrapping_add(offset as u64),
        })
    }

    fn store(&mut self, operand: &Operand, next: u64, value: u64) -> Result<(), CpuFault> {
        match *operand {
            Operand::Reg(r) => self.regs.write(r.id, r.width, r.high, value),
            Operand::Mem(mem) => {
                let address = self.address(operand, next);
                self.memory.write(address, mem.width, value)?;
            }
            // The decoder never produces these as destinations.
            Operand::Imm { .. } | Operand::Rel(_) => {}
        }
        Ok(())
    }

    fn push(&mut self, value: u64, width: Width) -> Result<(), CpuFault> {
        let rsp = self.regs.get(RegId::Rsp).wrapping_sub(width.bytes() as u64);
        self.memory.write(rsp, width, value)?;
        self.regs.write(RegId::Rsp, Width::Qword, false, rsp);
        Ok(())
    }

    fn pop(&mut self, width: Width) -> Result<u64, CpuFault> {
        let rsp = self.regs.get(RegId::Rsp);
        let value = self.memory.read(rsp, width)?;
        let rsp = rsp.wrapping_add(width.bytes() as u64);
        self.regs.write(RegId::Rsp, Width::Qword, false, rsp);
        Ok(value)
    }

    fn condition(&self, condition: Condition) -> bool {
        use Condition as C;
        let f = self.regs.flags;
        match condition {
            C::O => f.of,
            C::No => !f.of,
            C::B => f.cf,
            C::Ae => !f.cf,
            C::E => f.zf,
            C::Ne => !f.zf,
            C::Be => f.cf || f.zf,
            C::A => !f.cf && !f.zf,
            C::S => f.sf,
            C::Ns => !f.sf,
            C::P => f.pf,
            C::Np => !f.pf,
            C::L => f.sf != f.of,
            C::Ge => f.sf == f.of,
            C::Le => f.zf || f.sf != f.of,
            C::G => !f.zf && f.sf == f.of,
        }
    }

    // ----- execution -----

    fn execute(&mut self, ins: &DecodedInstruction) -> Result<StepOutcome, CpuFault> {
        use Mnemonic as M;
        let next = ins.address + ins.len as u64;
        let width = ins.width;
        let ops = &ins.operands;
        let mut target = next;
        let mut outcome = StepOutcome::Executed;

        match ins.mnemonic {
            M::Mov | M::Movzx => {
                let value = self.load(&ops[1], next)?;
                self.store(&ops[0], next, value)?;
            }
            M::Movsx | M::Movsxd => {
                let source = match ops[1] {
                    Operand::Reg(r) => r.width,
                    Operand::Mem(m) => m.width,
                    _ => width,
                };
                let value = source.sign_extend(self.load(&ops[1], next)?) as u64;
                self.store(&ops[0], next, value)?;
            }
            M::Lea => {
                let address = self.address(&ops[1], next);
                self.store(&ops[0], next, address)?;
            }
            M::Xchg => {
                let a = self.load(&ops[0], next)?;
                let b = self.load(&ops[1], next)?;
                // The first operand may be memory addressed by the second.
                self.store(&ops[0], next, b)?;
                self.store(&ops[1], next, a)?;
            }
            M::Push => {
                let value = self.load(&ops[0], next)?;
                self.push(value, width)?;
            }
            M::Pop => {
                let rsp = self.regs.get(RegId::Rsp);
                let value = self.pop(width)?;
                if let Err(fault) = self.store(&ops[0], next, value) {
                    self.regs.write(RegId::Rsp, Width::Qword, false, rsp);
                    return Err(fault);
                }
            }
            M::Add | M::Adc | M::Sub | M::Sbb | M::Cmp | M::And | M::Or | M::Xor | M::Test => {
                let a = self.load(&ops[0], next)?;
                let b = self.load(&ops[1], next)?;
                let mut flags = self.regs.flags;
                let carry = flags.cf;
                let result = match ins.mnemonic {
                    M::Add => flags.add(a, b, false, width),
                    M::Adc => flags.add(a, b, carry, width),
                    M::Sub | M::Cmp => flags.sub(a, b, false, width),
                    M::Sbb => flags.sub(a, b, carry, width),
                    M::Or => flags.logic(a | b, width),
                    M::Xor => flags.logic(a ^ b, width),
                    _ => flags.logic(a & b, width),
                };
                if !matches!(ins.mnemonic, M::Cmp | M::Test) {
                    self.store(&ops[0], next, result)?;
                }
                self.regs.flags = flags;
            }
            M::Inc | M::Dec | M::Neg | M::Not => {
                let a = self.load(&ops[0], next)?;
                let mut flags = self.regs.flags;
                let carry = flags.cf;
                let result = match ins.mnemonic {
                    M::Inc => flags.add(a, 1, false, width),
                    M::Dec => flags.sub(a, 1, false, width),
                    M::Neg => flags.sub(0, a, false, width),
                    _ => !a & width.mask(),
                };
                // INC and DEC preserve the carry flag.
                if matches!(ins.mnemonic, M::Inc | M::Dec) {
                    flags.cf = carry;
                }
                self.store(&ops[0], next, result)?;
                self.regs.flags = flags;
            }
            M::Shl | M::Shr | M::Sar | M::Rol | M::Ror => self.shift(ins, next)?,
            M::Mul => self.multiply(ins, next, false)?,
            M::Imul if ops.len() == 1 => self.multiply(ins, next, true)?,
            M::Imul => {
                let first = if ops.len() == 3 { 1 } else { 0 };
                let a = width.sign_extend(self.load(&ops[first], next)?);
                let b = width.sign_extend(self.load(&ops[first + 1], next)?);
                let full = i128::from(a) * i128::from(b);
                let result = full as u64 & width.mask();
                let lost = i128::from(width.sign_extend(result)) != full;
                self.store(&ops[0], next, result)?;
                self.regs.flags.set_result(result, width);
                self.regs.flags.cf = lost;
                self.regs.flags.of = lost;
            }
            M::Div => self.divide(ins, next, false)?,
            M::Idiv => self.divide(ins, next, true)?,
            M::SignExtendA => {
                let half = match width {
                    Width::Qword => Width::Dword,
                    Width::Dword => Width::Word,
                    _ => Width::Byte,
                };
                let value = half.sign_extend(self.regs.get(RegId::Rax)) as u64;
                self.regs.write(RegId::Rax, width, false, value);
            }
            M::SignExtendD => {
                let negative = self.regs.get(RegId::Rax) & width.sign_bit() != 0;
                let value = if negative { u64::MAX } else { 0 };
                self.regs.write(RegId::Rdx, width, false, value);
            }
            M::Jmp => target = self.load(&ops[0], next)?,
            M::Jcc(condition) => {
                if self.condition(condition) {
                    target = self.load(&ops[0], next)?;
                }
            }
            M::Loop | M::Loope | M::Loopne => {
                let count = self.regs.get(RegId::Rcx).wrapping_sub(1);
                self.regs.write(RegId::Rcx, Width::Qword, false, count);
                let allowed = match ins.mnemonic {
                    M::Loope => self.regs.flags.zf,
                    M::Loopne => !self.regs.flags.zf,
                    _ => true,
                };
                if count != 0 && allowed {
                    target = self.load(&ops[0], next)?;
                }
            }
            M::Call => {
                let destination = self.load(&ops[0], next)?;
                self.push(next, Width::Qword)?;
                target = destination;
            }
            M::Ret => {
                // Returning from the outermost frame ends the program.
                if self.regs.get(RegId::Rsp) == STACK_TOP {
                    self.halted = true;
                    outcome = StepOutcome::Halted;
                } else {
                    target = self.pop(Width::Qword)?;
                    if let Some(extra) = ops.first() {
                        let rsp = self.regs.get(RegId::Rsp);
                        let rsp = rsp.wrapping_add(self.load(extra, next)?);
                        self.regs.write(RegId::Rsp, Width::Qword, false, rsp);
                    }
                }
            }
            M::Nop => {}
            M::Hlt => {
                self.halted = true;
                outcome = StepOutcome::Halted;
            }
            M::Syscall => outcome = StepOutcome::Syscall(self.syscall(next)),
            M::Int => {
                let vector = self.load(&ops[0], next)? as u8;
                outcome = match vector {
                    3 => StepOutcome::BreakpointHit,
                    0x10 => self.video_services()?,
                    0x16 => self.bios_keyboard()?,
                    0x21 => self.dos_input()?,
                    _ => return Err(CpuFault::UnsupportedInterrupt { vector }),
                };
            }
            M::Clc => self.regs.flags.cf = false,
            M::Stc => self.regs.flags.cf = true,
            M::Cld => self.regs.flags.df = false,
            M::Std => self.regs.flags.df = true,
        }

        self.regs.rip = target;
        Ok(outcome)
    }

    fn shift(&mut self, ins: &DecodedInstruction, next: u64) -> Result<(), CpuFault> {
        use Mnemonic as M;
        let width = ins.width;
        let bits = width.bits();
        let value = self.load(&ins.operands[0], next)?;
        let limit = if width == Width::Qword { 63 } else { 31 };
        let count = self.load(&ins.operands[1], next)? as u32 & limit;
        if count == 0 {
            // Flags stay; a 32-bit destination is still zero-extended.
            return self.store(&ins.operands[0], next, value);
        }
        let msb = |x: u64| x & width.sign_bit() != 0;
        let mut flags = self.regs.flags;
        let turn = count % bits;
        let result = match ins.mnemonic {
            M::Shl => {
                flags.cf = count <= bits && (value >> (bits - count)) & 1 != 0;
                let result = (value << count) & width.mask();
                flags.of = msb(result) != flags.cf;
                result
            }
            M::Shr => {
                flags.cf = (value >> (count - 1)) & 1 != 0;
                flags.of = msb(value);
                value >> count
            }
            M::Sar => {
                let signed = width.sign_extend(value);
                flags.cf = (signed >> (count - 1)) & 1 != 0;
                flags.of = false;
                (signed >> count) as u64 & width.mask()
            }
            M::Rol => {
                let result = if turn == 0 {
                    value
                } else {
                    ((value << turn) | (value >> (bits - turn))) & width.mask()
                };
                flags.cf = result & 1 != 0;
                flags.of = msb(result) != flags.cf;
                result
            }
            _ => {
                let result = if turn == 0 {
                    value
                } else {
                    ((value >> turn) | (value << (bits - turn))) & width.mask()
                };
                flags.cf = msb(result);
                flags.of = msb(result) != (result & (width.sign_bit() >> 1) != 0);
                result
            }
        };
        if !matches!(ins.mnemonic, M::Rol | M::Ror) {
            flags.set_result(result, width);
        }
        self.store(&ins.operands[0], next, result)?;
        self.regs.flags = flags;
        Ok(())
    }

    /// One-operand MUL and IMUL: the double-width product goes to AX or xDX:xAX.
    fn multiply(
        &mut self,
        ins: &DecodedInstruction,
        next: u64,
        signed: bool,
    ) -> Result<(), CpuFault> {
        let width = ins.width;
        let source = self.load(&ins.operands[0], next)?;
        let a = self.regs.read(RegId::Rax, width, false);
        let (product, overflow) = if signed {
            let full = i128::from(width.sign_extend(a)) * i128::from(width.sign_extend(source));
            let low = width.sign_extend(full as u64);
            (full as u128, i128::from(low) != full)
        } else {
            let full = u128::from(a) * u128::from(source);
            (full, full >> width.bits() != 0)
        };
        let low = product as u64 & width.mask();
        let high = (product >> width.bits()) as u64 & width.mask();
        if width == Width::Byte {
            self.regs
                .write(RegId::Rax, Width::Word, false, (high << 8) | low);
        } else {
            self.regs.write(RegId::Rax, width, false, low);
            self.regs.write(RegId::Rdx, width, false, high);
        }
        self.regs.flags.cf = overflow;
        self.regs.flags.of = overflow;
        Ok(())
    }

    fn divide(
        &mut self,
        ins: &DecodedInstruction,
        next: u64,
        signed: bool,
    ) -> Result<(), CpuFault> {
        let width = ins.width;
        let bits = width.bits();
        let fault = CpuFault::DivideError { rip: ins.address };
        let divisor = self.load(&ins.operands[0], next)?;
        if divisor == 0 {
            return Err(CpuFault::DivideByZero { rip: ins.address });
        }
        let dividend: u128 = if width == Width::Byte {
            u128::from(self.regs.read(RegId::Rax, Width::Word, false))
        } else {
            let high = u128::from(self.regs.read(RegId::Rdx, width, false));
            (high << bits) | u128::from(self.regs.read(RegId::Rax, width, false))
        };

        let (quotient, remainder) = if signed {
            let shift = 128 - 2 * bits;
            let dividend = ((dividend << shift) as i128) >> shift;
            let divisor = i128::from(width.sign_extend(divisor));
            let q = dividend.checked_div(divisor).ok_or(fault.clone())?;
            if q != i128::from(width.sign_extend(q as u64)) {
                return Err(fault);
            }
            (q as u64, (dividend % divisor) as u64)
        } else {
            let divisor = u128::from(divisor);
            let q = dividend.checked_div(divisor).ok_or(fault.clone())?;
            if q > u128::from(width.mask()) {
                return Err(fault);
            }
            (q as u64, (dividend % divisor) as u64)
        };

        if width == Width::Byte {
            let ax = (remainder & 0xFF) << 8 | (quotient & 0xFF);
            self.regs.write(RegId::Rax, Width::Word, false, ax);
        } else {
            self.regs.write(RegId::Rax, width, false, quotient);
            self.regs.write(RegId::Rdx, width, false, remainder);
        }
        Ok(())
    }

    fn syscall(&mut self, next: u64) -> SyscallEvent {
        let number = self.regs.get(RegId::Rax);
        let fd = self.regs.get(RegId::Rdi);
        let buffer = self.regs.get(RegId::Rsi);
        let count = self.regs.get(RegId::Rdx);
        // As on real hardware, SYSCALL overwrites RCX and R11.
        let rflags = self.regs.flags.to_rflags();
        self.regs.write(RegId::Rcx, Width::Qword, false, next);
        self.regs.write(RegId::R11, Width::Qword, false, rflags);

        let size = usize::try_from(count).unwrap_or(usize::MAX);
        let (result, event) = match number {
            0 if fd == 0 => {
                let size = size.min(self.stdin.len());
                match MemoryBus::range(buffer, usize::try_from(count).unwrap_or(usize::MAX))
                    .and_then(|_| MemoryBus::range(buffer, size))
                {
                    Ok(range) => {
                        self.memory.record(range.clone());
                        let input: Vec<u8> = self.stdin.drain(..size).collect();
                        self.memory.ram[range].copy_from_slice(&input);
                        self.output_len = self.output_len.saturating_add(input.len() as u64);
                        self.stdin_consumed = input.clone();
                        let event = SyscallEvent::Read {
                            data: input,
                            echo: true,
                        };
                        (size as u64, event)
                    }
                    // An empty read is fine wherever it points.
                    Err(_) if size == 0 => (
                        0,
                        SyscallEvent::Read {
                            data: Vec::new(),
                            echo: false,
                        },
                    ),
                    Err(_) => (EFAULT, SyscallEvent::Failed { number }),
                }
            }
            1 if fd == 1 || fd == 2 => match self.memory.slice(buffer, size) {
                Ok(data) => {
                    let data = data.to_vec();
                    self.output_len = self.output_len.saturating_add(data.len() as u64);
                    (count, SyscallEvent::Write { fd, data })
                }
                Err(_) => (EFAULT, SyscallEvent::Failed { number }),
            },
            0 | 1 => (EBADF, SyscallEvent::Failed { number }),
            60 => {
                self.halted = true;
                return SyscallEvent::Exit { code: fd };
            }
            _ => (ENOSYS, SyscallEvent::Failed { number }),
        };
        self.regs.write(RegId::Rax, Width::Qword, false, result);
        event
    }
}
