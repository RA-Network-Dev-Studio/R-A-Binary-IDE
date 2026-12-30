//! The 64-bit register file, its sub-register views and RFLAGS.

use std::collections::HashSet;

/// Operand size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Byte,
    Word,
    Dword,
    Qword,
}

impl Width {
    pub fn bytes(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Word => 2,
            Self::Dword => 4,
            Self::Qword => 8,
        }
    }

    pub fn bits(self) -> u32 {
        self.bytes() as u32 * 8
    }

    pub fn mask(self) -> u64 {
        u64::MAX >> (64 - self.bits())
    }

    pub fn sign_bit(self) -> u64 {
        1 << (self.bits() - 1)
    }

    /// The low `self.bits()` of `value`, read as a signed number.
    pub fn sign_extend(self, value: u64) -> i64 {
        let shift = 64 - self.bits();
        ((value << shift) as i64) >> shift
    }
}

/// A general-purpose register, numbered as in the instruction encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegId {
    Rax,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}

impl RegId {
    pub const ALL: [RegId; 16] = [
        Self::Rax,
        Self::Rcx,
        Self::Rdx,
        Self::Rbx,
        Self::Rsp,
        Self::Rbp,
        Self::Rsi,
        Self::Rdi,
        Self::R8,
        Self::R9,
        Self::R10,
        Self::R11,
        Self::R12,
        Self::R13,
        Self::R14,
        Self::R15,
    ];

    pub fn from_index(index: u8) -> Self {
        Self::ALL[usize::from(index & 15)]
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// The assembler name of a view. `high` selects AH, CH, DH or BH.
    pub fn name(self, width: Width, high: bool) -> &'static str {
        const Q: [&str; 16] = [
            "RAX", "RCX", "RDX", "RBX", "RSP", "RBP", "RSI", "RDI", "R8", "R9", "R10", "R11",
            "R12", "R13", "R14", "R15",
        ];
        const D: [&str; 16] = [
            "EAX", "ECX", "EDX", "EBX", "ESP", "EBP", "ESI", "EDI", "R8D", "R9D", "R10D", "R11D",
            "R12D", "R13D", "R14D", "R15D",
        ];
        const W: [&str; 16] = [
            "AX", "CX", "DX", "BX", "SP", "BP", "SI", "DI", "R8W", "R9W", "R10W", "R11W", "R12W",
            "R13W", "R14W", "R15W",
        ];
        const B: [&str; 16] = [
            "AL", "CL", "DL", "BL", "SPL", "BPL", "SIL", "DIL", "R8B", "R9B", "R10B", "R11B",
            "R12B", "R13B", "R14B", "R15B",
        ];
        const H: [&str; 4] = ["AH", "CH", "DH", "BH"];
        match width {
            Width::Qword => Q[self.index()],
            Width::Dword => D[self.index()],
            Width::Word => W[self.index()],
            Width::Byte if high => H[self.index() & 3],
            Width::Byte => B[self.index()],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuFlags {
    pub cf: bool,
    pub pf: bool,
    pub zf: bool,
    pub sf: bool,
    pub df: bool,
    pub of: bool,
}

impl CpuFlags {
    /// The architectural RFLAGS layout. Bit 1 always reads as one.
    pub fn to_rflags(self) -> u64 {
        2 | u64::from(self.cf)
            | u64::from(self.pf) << 2
            | u64::from(self.zf) << 6
            | u64::from(self.sf) << 7
            | u64::from(self.df) << 10
            | u64::from(self.of) << 11
    }

    /// Sets ZF, SF and PF from a result.
    pub fn set_result(&mut self, result: u64, width: Width) {
        let result = result & width.mask();
        self.zf = result == 0;
        self.sf = result & width.sign_bit() != 0;
        self.pf = (result as u8).count_ones() % 2 == 0;
    }

    pub fn add(&mut self, a: u64, b: u64, carry: bool, width: Width) -> u64 {
        let (a, b) = (a & width.mask(), b & width.mask());
        let full = u128::from(a) + u128::from(b) + u128::from(carry);
        let result = full as u64 & width.mask();
        self.cf = full > u128::from(width.mask());
        self.of = !(a ^ b) & (a ^ result) & width.sign_bit() != 0;
        self.set_result(result, width);
        result
    }

    pub fn sub(&mut self, a: u64, b: u64, borrow: bool, width: Width) -> u64 {
        let (a, b) = (a & width.mask(), b & width.mask());
        let result = a.wrapping_sub(b).wrapping_sub(u64::from(borrow)) & width.mask();
        self.cf = u128::from(a) < u128::from(b) + u128::from(borrow);
        self.of = (a ^ b) & (a ^ result) & width.sign_bit() != 0;
        self.set_result(result, width);
        result
    }

    /// AND, OR, XOR and TEST: CF and OF are cleared.
    pub fn logic(&mut self, result: u64, width: Width) -> u64 {
        self.cf = false;
        self.of = false;
        self.set_result(result, width);
        result & width.mask()
    }
}

#[derive(Clone, Debug, Default)]
pub struct RegisterFile {
    gpr: [u64; 16],
    pub rip: u64,
    pub flags: CpuFlags,
    /// Registers written by the most recently executed instruction.
    pub last_modified_regs: HashSet<RegId>,
}

impl RegisterFile {
    pub fn get(&self, reg: RegId) -> u64 {
        self.gpr[reg.index()]
    }

    pub fn read(&self, reg: RegId, width: Width, high: bool) -> u64 {
        let shift = if high { 8 } else { 0 };
        (self.gpr[reg.index()] >> shift) & width.mask()
    }

    /// Writes a view. A 32-bit write clears the upper half of the register;
    /// 8 and 16-bit writes leave all other bits alone.
    pub fn write(&mut self, reg: RegId, width: Width, high: bool, value: u64) {
        let shift = if high { 8 } else { 0 };
        let slot = &mut self.gpr[reg.index()];
        *slot = match width {
            Width::Qword => value,
            Width::Dword => value & width.mask(),
            Width::Word | Width::Byte => {
                let mask = width.mask() << shift;
                (*slot & !mask) | ((value << shift) & mask)
            }
        };
        self.last_modified_regs.insert(reg);
    }
}
