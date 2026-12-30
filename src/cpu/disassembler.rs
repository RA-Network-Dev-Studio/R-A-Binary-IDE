//! x86-64 instruction decoder and Intel-syntax formatter. The emulator
//! executes exactly what this decoder produces, so the editor's disassembly
//! and the machine's behaviour cannot drift apart.

use std::fmt;

use super::registers::{RegId, Width};

/// Architectural limit on the length of one instruction.
pub const MAX_INSTRUCTION_LEN: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The bytes end in the middle of an instruction.
    Truncated,
    /// Not an instruction this decoder supports.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    O,
    No,
    B,
    Ae,
    E,
    Ne,
    Be,
    A,
    S,
    Ns,
    P,
    Np,
    L,
    Ge,
    Le,
    G,
}

impl Condition {
    const ALL: [Condition; 16] = [
        Self::O,
        Self::No,
        Self::B,
        Self::Ae,
        Self::E,
        Self::Ne,
        Self::Be,
        Self::A,
        Self::S,
        Self::Ns,
        Self::P,
        Self::Np,
        Self::L,
        Self::Ge,
        Self::Le,
        Self::G,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mnemonic {
    Mov,
    Movzx,
    Movsx,
    Movsxd,
    Lea,
    Xchg,
    Push,
    Pop,
    Add,
    Or,
    Adc,
    Sbb,
    And,
    Sub,
    Xor,
    Cmp,
    Test,
    Inc,
    Dec,
    Neg,
    Not,
    Imul,
    Mul,
    Div,
    Idiv,
    Shl,
    Shr,
    Sar,
    Rol,
    Ror,
    Jmp,
    Jcc(Condition),
    Loop,
    Loope,
    Loopne,
    Call,
    Ret,
    Nop,
    Hlt,
    Syscall,
    Int,
    Clc,
    Stc,
    Cld,
    Std,
    /// CBW, CWDE or CDQE, depending on the width.
    SignExtendA,
    /// CWD, CDQ or CQO, depending on the width.
    SignExtendD,
}

const ALU: [Mnemonic; 8] = [
    Mnemonic::Add,
    Mnemonic::Or,
    Mnemonic::Adc,
    Mnemonic::Sbb,
    Mnemonic::And,
    Mnemonic::Sub,
    Mnemonic::Xor,
    Mnemonic::Cmp,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reg {
    pub id: RegId,
    pub width: Width,
    /// AH, CH, DH or BH.
    pub high: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mem {
    pub base: Option<RegId>,
    pub index: Option<(RegId, u8)>,
    pub disp: i64,
    pub rip_relative: bool,
    pub width: Width,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Reg(Reg),
    Mem(Mem),
    /// Already extended to 64 bits; `signed` records how.
    Imm {
        value: u64,
        signed: bool,
    },
    /// Branch displacement from the end of the instruction.
    Rel(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedInstruction {
    pub address: u64,
    pub len: usize,
    pub mnemonic: Mnemonic,
    pub width: Width,
    pub operands: Vec<Operand>,
}

#[derive(Clone, Copy, Default)]
struct Rex {
    present: bool,
    w: bool,
    r: u8,
    x: u8,
    b: u8,
}

struct Decoder<'a> {
    bytes: &'a [u8],
    pos: usize,
    rex: Rex,
    operand_override: bool,
    rip_displacement: Option<usize>,
    relative_displacement: Option<(usize, usize)>,
}

impl Decoder<'_> {
    fn u8(&mut self) -> Result<u8, DecodeError> {
        if self.pos >= MAX_INSTRUCTION_LEN {
            return Err(DecodeError::Unknown);
        }
        let byte = *self.bytes.get(self.pos).ok_or(DecodeError::Truncated)?;
        self.pos += 1;
        Ok(byte)
    }

    /// A little-endian value of `count` bytes.
    fn le(&mut self, count: usize) -> Result<u64, DecodeError> {
        let mut value = 0;
        for i in 0..count {
            value |= u64::from(self.u8()?) << (8 * i);
        }
        Ok(value)
    }

    fn signed(&mut self, width: Width) -> Result<i64, DecodeError> {
        Ok(width.sign_extend(self.le(width.bytes())?))
    }

    fn operand_width(&self) -> Width {
        if self.rex.w {
            Width::Qword
        } else if self.operand_override {
            Width::Word
        } else {
            Width::Dword
        }
    }

    fn stack_width(&self) -> Width {
        if self.operand_override && !self.rex.w {
            Width::Word
        } else {
            Width::Qword
        }
    }

    fn reg(&self, number: u8, width: Width) -> Operand {
        // Without REX, byte registers 4..=7 are AH, CH, DH, BH.
        let high = width == Width::Byte && !self.rex.present && (4..8).contains(&number);
        let id = RegId::from_index(if high { number - 4 } else { number });
        Operand::Reg(Reg { id, width, high })
    }

    fn signed_imm(&mut self, encoded: Width) -> Result<Operand, DecodeError> {
        Ok(Operand::Imm {
            value: self.signed(encoded)? as u64,
            signed: true,
        })
    }

    fn unsigned_imm(&mut self, encoded: Width) -> Result<Operand, DecodeError> {
        Ok(Operand::Imm {
            value: self.le(encoded.bytes())?,
            signed: false,
        })
    }

    /// The "z" immediate: 16 bits with 0x66, otherwise 32 bits.
    fn imm_z(&mut self, width: Width) -> Result<Operand, DecodeError> {
        self.signed_imm(if width == Width::Word {
            Width::Word
        } else {
            Width::Dword
        })
    }

    fn rel(&mut self, width: Width) -> Result<Operand, DecodeError> {
        self.relative_displacement = Some((self.pos, width.bytes()));
        Ok(Operand::Rel(self.signed(width)?))
    }

    /// Returns the ModR/M `reg` field (with REX.R) and the r/m operand.
    fn modrm(&mut self, width: Width) -> Result<(u8, Operand), DecodeError> {
        let byte = self.u8()?;
        let (mode, reg, rm) = (byte >> 6, (byte >> 3) & 7, byte & 7);
        let reg = reg | self.rex.r;
        if mode == 3 {
            return Ok((reg, self.reg(rm | self.rex.b, width)));
        }
        let mut mem = Mem {
            base: None,
            index: None,
            disp: 0,
            rip_relative: false,
            width,
        };
        let mut disp32 = mode == 2;
        if rm == 4 {
            let sib = self.u8()?;
            let index = ((sib >> 3) & 7) | self.rex.x;
            if index != 4 {
                mem.index = Some((RegId::from_index(index), 1 << (sib >> 6)));
            }
            if sib & 7 == 5 && mode == 0 {
                disp32 = true;
            } else {
                mem.base = Some(RegId::from_index((sib & 7) | self.rex.b));
            }
        } else if rm == 5 && mode == 0 {
            mem.rip_relative = true;
            disp32 = true;
        } else {
            mem.base = Some(RegId::from_index(rm | self.rex.b));
        }
        if mode == 1 {
            mem.disp = self.signed(Width::Byte)?;
        } else if disp32 {
            if mem.rip_relative {
                self.rip_displacement = Some(self.pos);
            }
            mem.disp = self.signed(Width::Dword)?;
        }
        Ok((reg, Operand::Mem(mem)))
    }

    fn instruction(&mut self, opcode: u8) -> Result<(Mnemonic, Width, Vec<Operand>), DecodeError> {
        use Mnemonic as M;
        let v = self.operand_width();
        // Even opcodes of most pairs are the 8-bit form.
        let w = if opcode & 1 == 0 { Width::Byte } else { v };
        let low = (opcode & 7) | self.rex.b;

        Ok(match opcode {
            0x00..=0x3D if opcode & 7 < 6 => {
                let op = ALU[usize::from(opcode >> 3)];
                let operands = match opcode & 7 {
                    0 | 1 => {
                        let (reg, rm) = self.modrm(w)?;
                        vec![rm, self.reg(reg, w)]
                    }
                    2 | 3 => {
                        let (reg, rm) = self.modrm(w)?;
                        vec![self.reg(reg, w), rm]
                    }
                    4 => vec![self.reg(0, w), self.unsigned_imm(Width::Byte)?],
                    _ => {
                        let w = v;
                        return Ok((op, w, vec![self.reg(0, w), self.imm_z(w)?]));
                    }
                };
                let width = if opcode & 7 == 4 || opcode & 1 == 0 {
                    Width::Byte
                } else {
                    v
                };
                (op, width, operands)
            }
            0x0F => return self.two_byte(),
            0x50..=0x57 => {
                let width = self.stack_width();
                (M::Push, width, vec![self.reg(low, width)])
            }
            0x58..=0x5F => {
                let width = self.stack_width();
                (M::Pop, width, vec![self.reg(low, width)])
            }
            0x63 => {
                let source = if v == Width::Word {
                    Width::Word
                } else {
                    Width::Dword
                };
                let (reg, rm) = self.modrm(source)?;
                (M::Movsxd, v, vec![self.reg(reg, v), rm])
            }
            0x68 => {
                let width = self.stack_width();
                (M::Push, width, vec![self.imm_z(width)?])
            }
            0x6A => {
                let width = self.stack_width();
                (M::Push, width, vec![self.signed_imm(Width::Byte)?])
            }
            0x69 | 0x6B => {
                let (reg, rm) = self.modrm(v)?;
                let imm = if opcode == 0x69 {
                    self.imm_z(v)?
                } else {
                    self.signed_imm(Width::Byte)?
                };
                (M::Imul, v, vec![self.reg(reg, v), rm, imm])
            }
            0x70..=0x7F => {
                let condition = Condition::ALL[usize::from(opcode & 15)];
                (
                    M::Jcc(condition),
                    Width::Qword,
                    vec![self.rel(Width::Byte)?],
                )
            }
            0x80 | 0x81 | 0x83 => {
                let width = if opcode == 0x80 { Width::Byte } else { v };
                let (reg, rm) = self.modrm(width)?;
                let imm = match opcode {
                    0x80 => self.unsigned_imm(Width::Byte)?,
                    0x81 => self.imm_z(width)?,
                    _ => self.signed_imm(Width::Byte)?,
                };
                (ALU[usize::from(reg & 7)], width, vec![rm, imm])
            }
            0x84..=0x8B => {
                let op = match opcode {
                    0x84 | 0x85 => M::Test,
                    0x86 | 0x87 => M::Xchg,
                    _ => M::Mov,
                };
                let (reg, rm) = self.modrm(w)?;
                let reg = self.reg(reg, w);
                let operands = if matches!(opcode, 0x8A | 0x8B) {
                    vec![reg, rm]
                } else {
                    vec![rm, reg]
                };
                (op, w, operands)
            }
            0x8D => {
                let (reg, rm) = self.modrm(v)?;
                if !matches!(rm, Operand::Mem(_)) {
                    return Err(DecodeError::Unknown);
                }
                (M::Lea, v, vec![self.reg(reg, v), rm])
            }
            0x8F => {
                let width = self.stack_width();
                let (reg, rm) = self.modrm(width)?;
                if reg & 7 != 0 {
                    return Err(DecodeError::Unknown);
                }
                (M::Pop, width, vec![rm])
            }
            0x90 if self.rex.b == 0 => (M::Nop, v, vec![]),
            0x90..=0x97 => (M::Xchg, v, vec![self.reg(low, v), self.reg(0, v)]),
            0x98 => (M::SignExtendA, v, vec![]),
            0x99 => (M::SignExtendD, v, vec![]),
            0xA8 => (
                M::Test,
                Width::Byte,
                vec![self.reg(0, Width::Byte), self.unsigned_imm(Width::Byte)?],
            ),
            0xA9 => (M::Test, v, vec![self.reg(0, v), self.imm_z(v)?]),
            0xB0..=0xB7 => (
                M::Mov,
                Width::Byte,
                vec![self.reg(low, Width::Byte), self.unsigned_imm(Width::Byte)?],
            ),
            // With REX.W this is the only instruction with a 64-bit immediate.
            0xB8..=0xBF => (M::Mov, v, vec![self.reg(low, v), self.unsigned_imm(v)?]),
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                let (reg, rm) = self.modrm(w)?;
                let op = match reg & 7 {
                    0 => M::Rol,
                    1 => M::Ror,
                    4 | 6 => M::Shl,
                    5 => M::Shr,
                    7 => M::Sar,
                    _ => return Err(DecodeError::Unknown),
                };
                let count = match opcode {
                    0xC0 | 0xC1 => self.unsigned_imm(Width::Byte)?,
                    0xD0 | 0xD1 => Operand::Imm {
                        value: 1,
                        signed: false,
                    },
                    _ => self.reg(1, Width::Byte),
                };
                (op, w, vec![rm, count])
            }
            0xC2 => (M::Ret, Width::Qword, vec![self.unsigned_imm(Width::Word)?]),
            0xC3 => (M::Ret, Width::Qword, vec![]),
            0xC6 | 0xC7 => {
                let (reg, rm) = self.modrm(w)?;
                if reg & 7 != 0 {
                    return Err(DecodeError::Unknown);
                }
                let imm = match w {
                    Width::Byte => self.unsigned_imm(Width::Byte)?,
                    // imm32, sign-extended to the 64-bit destination.
                    Width::Qword => self.signed_imm(Width::Dword)?,
                    _ => self.unsigned_imm(w)?,
                };
                (M::Mov, w, vec![rm, imm])
            }
            0xCC => (
                M::Int,
                Width::Byte,
                vec![Operand::Imm {
                    value: 3,
                    signed: false,
                }],
            ),
            0xCD => (M::Int, Width::Byte, vec![self.unsigned_imm(Width::Byte)?]),
            0xE0..=0xE2 => {
                let op = [M::Loopne, M::Loope, M::Loop][usize::from(opcode - 0xE0)];
                (op, Width::Qword, vec![self.rel(Width::Byte)?])
            }
            0xE8 => (M::Call, Width::Qword, vec![self.rel(Width::Dword)?]),
            0xE9 => (M::Jmp, Width::Qword, vec![self.rel(Width::Dword)?]),
            0xEB => (M::Jmp, Width::Qword, vec![self.rel(Width::Byte)?]),
            0xF4 => (M::Hlt, v, vec![]),
            0xF6 | 0xF7 => {
                let (reg, rm) = self.modrm(w)?;
                match reg & 7 {
                    0 | 1 => {
                        let imm = if w == Width::Byte {
                            self.unsigned_imm(Width::Byte)?
                        } else {
                            self.imm_z(w)?
                        };
                        (M::Test, w, vec![rm, imm])
                    }
                    group => {
                        let op = [M::Not, M::Neg, M::Mul, M::Imul, M::Div, M::Idiv]
                            [usize::from(group - 2)];
                        (op, w, vec![rm])
                    }
                }
            }
            0xF8 => (M::Clc, v, vec![]),
            0xF9 => (M::Stc, v, vec![]),
            0xFC => (M::Cld, v, vec![]),
            0xFD => (M::Std, v, vec![]),
            0xFE | 0xFF => {
                // Peek at /r: calls, jumps and pushes default to 64 bits.
                let group = (*self.bytes.get(self.pos).ok_or(DecodeError::Truncated)? >> 3) & 7;
                let (op, width) = match (opcode, group) {
                    (_, 0) => (M::Inc, w),
                    (_, 1) => (M::Dec, w),
                    (0xFF, 2) => (M::Call, Width::Qword),
                    (0xFF, 4) => (M::Jmp, Width::Qword),
                    (0xFF, 6) => (M::Push, self.stack_width()),
                    _ => return Err(DecodeError::Unknown),
                };
                let (_, rm) = self.modrm(width)?;
                (op, width, vec![rm])
            }
            _ => return Err(DecodeError::Unknown),
        })
    }

    fn two_byte(&mut self) -> Result<(Mnemonic, Width, Vec<Operand>), DecodeError> {
        use Mnemonic as M;
        let v = self.operand_width();
        let opcode = self.u8()?;
        Ok(match opcode {
            0x05 => (M::Syscall, v, vec![]),
            // Multi-byte NOP.
            0x1F => {
                let (_, rm) = self.modrm(v)?;
                (M::Nop, v, vec![rm])
            }
            0x80..=0x8F => {
                let condition = Condition::ALL[usize::from(opcode & 15)];
                (
                    M::Jcc(condition),
                    Width::Qword,
                    vec![self.rel(Width::Dword)?],
                )
            }
            0xAF => {
                let (reg, rm) = self.modrm(v)?;
                (M::Imul, v, vec![self.reg(reg, v), rm])
            }
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                let source = if opcode & 1 == 0 {
                    Width::Byte
                } else {
                    Width::Word
                };
                let op = if opcode < 0xB8 { M::Movzx } else { M::Movsx };
                let (reg, rm) = self.modrm(source)?;
                (op, v, vec![self.reg(reg, v), rm])
            }
            _ => return Err(DecodeError::Unknown),
        })
    }
}

/// Decodes the instruction at the start of `bytes`, located at `address`.
pub fn decode(bytes: &[u8], address: u64) -> Result<DecodedInstruction, DecodeError> {
    decode_with_layout(bytes, address).map(|(instruction, _)| instruction)
}

/// Byte positions of address fields found by the same decoder used by the VM.
#[derive(Clone, Copy, Debug, Default)]
pub struct InstructionLayout {
    pub rip_displacement: Option<usize>,
    pub relative_displacement: Option<(usize, usize)>,
}

pub fn decode_with_layout(
    bytes: &[u8],
    address: u64,
) -> Result<(DecodedInstruction, InstructionLayout), DecodeError> {
    let mut decoder = Decoder {
        bytes,
        pos: 0,
        rex: Rex::default(),
        operand_override: false,
        rip_displacement: None,
        relative_displacement: None,
    };
    let opcode = loop {
        let byte = decoder.u8()?;
        match byte {
            0x66 => {
                decoder.operand_override = true;
                // A REX prefix only counts when it is next to the opcode.
                decoder.rex = Rex::default();
            }
            0x40..=0x4F => {
                decoder.rex = Rex {
                    present: true,
                    w: byte & 8 != 0,
                    r: (byte & 4) << 1,
                    x: (byte & 2) << 2,
                    b: (byte & 1) << 3,
                };
            }
            _ => break byte,
        }
    };
    let (mnemonic, width, operands) = decoder.instruction(opcode)?;
    Ok((
        DecodedInstruction {
            address,
            len: decoder.pos,
            mnemonic,
            width,
            operands,
        },
        InstructionLayout {
            rip_displacement: decoder.rip_displacement,
            relative_displacement: decoder.relative_displacement,
        },
    ))
}

fn number(value: u64) -> String {
    if value < 256 {
        value.to_string()
    } else {
        format!("0x{value:X}")
    }
}

impl DecodedInstruction {
    pub fn mnemonic_name(&self) -> &'static str {
        use Mnemonic as M;
        let by_width = |names: [&'static str; 3]| match self.width {
            Width::Qword => names[2],
            Width::Dword => names[1],
            Width::Word | Width::Byte => names[0],
        };
        match self.mnemonic {
            M::Mov => "MOV",
            M::Movzx => "MOVZX",
            M::Movsx => "MOVSX",
            M::Movsxd => "MOVSXD",
            M::Lea => "LEA",
            M::Xchg => "XCHG",
            M::Push => "PUSH",
            M::Pop => "POP",
            M::Add => "ADD",
            M::Or => "OR",
            M::Adc => "ADC",
            M::Sbb => "SBB",
            M::And => "AND",
            M::Sub => "SUB",
            M::Xor => "XOR",
            M::Cmp => "CMP",
            M::Test => "TEST",
            M::Inc => "INC",
            M::Dec => "DEC",
            M::Neg => "NEG",
            M::Not => "NOT",
            M::Imul => "IMUL",
            M::Mul => "MUL",
            M::Div => "DIV",
            M::Idiv => "IDIV",
            M::Shl => "SHL",
            M::Shr => "SHR",
            M::Sar => "SAR",
            M::Rol => "ROL",
            M::Ror => "ROR",
            M::Jmp => "JMP",
            M::Jcc(condition) => [
                "JO", "JNO", "JB", "JAE", "JE", "JNZ", "JBE", "JA", "JS", "JNS", "JP", "JNP", "JL",
                "JGE", "JLE", "JG",
            ][condition as usize],
            M::Loop => "LOOP",
            M::Loope => "LOOPE",
            M::Loopne => "LOOPNE",
            M::Call => "CALL",
            M::Ret => "RET",
            M::Nop => "NOP",
            M::Hlt => "HLT",
            M::Syscall => "SYSCALL",
            M::Int => "INT",
            M::Clc => "CLC",
            M::Stc => "STC",
            M::Cld => "CLD",
            M::Std => "STD",
            M::SignExtendA => by_width(["CBW", "CWDE", "CDQE"]),
            M::SignExtendD => by_width(["CWD", "CDQ", "CQO"]),
        }
    }

    fn format_operand(&self, operand: &Operand) -> String {
        match *operand {
            Operand::Reg(reg) => reg.id.name(reg.width, reg.high).to_string(),
            Operand::Imm {
                value,
                signed: true,
            } => (value as i64).to_string(),
            Operand::Imm { value, .. } => number(value),
            Operand::Rel(offset) => {
                let next = self.address.wrapping_add(self.len as u64);
                format!("0x{:04X}", next.wrapping_add(offset as u64))
            }
            Operand::Mem(mem) => {
                let mut terms = Vec::new();
                if mem.rip_relative {
                    terms.push("RIP".to_string());
                }
                if let Some(base) = mem.base {
                    terms.push(base.name(Width::Qword, false).to_string());
                }
                if let Some((index, scale)) = mem.index {
                    let name = index.name(Width::Qword, false);
                    terms.push(if scale == 1 {
                        name.to_string()
                    } else {
                        format!("{name}*{scale}")
                    });
                }
                let mut address = terms.join("+");
                if address.is_empty() {
                    address = format!("0x{:X}", mem.disp);
                } else if mem.disp != 0 {
                    address.push(if mem.disp < 0 { '-' } else { '+' });
                    address.push_str(&number(mem.disp.unsigned_abs()));
                }

                // Name the size only when no register operand implies it.
                let implied = self.operands.iter().any(|o| matches!(o, Operand::Reg(_)));
                let explicit = matches!(
                    self.mnemonic,
                    Mnemonic::Movzx
                        | Mnemonic::Movsx
                        | Mnemonic::Movsxd
                        | Mnemonic::Shl
                        | Mnemonic::Shr
                        | Mnemonic::Sar
                        | Mnemonic::Rol
                        | Mnemonic::Ror
                );
                if self.mnemonic != Mnemonic::Lea && (!implied || explicit) {
                    let size = match mem.width {
                        Width::Byte => "BYTE",
                        Width::Word => "WORD",
                        Width::Dword => "DWORD",
                        Width::Qword => "QWORD",
                    };
                    format!("{size} PTR [{address}]")
                } else {
                    format!("[{address}]")
                }
            }
        }
    }
}

impl fmt::Display for DecodedInstruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.mnemonic_name())?;
        for (i, operand) in self.operands.iter().enumerate() {
            let separator = if i == 0 { " " } else { ", " };
            write!(f, "{separator}{}", self.format_operand(operand))?;
        }
        Ok(())
    }
}

/// Disassembles everything on one editor line. Unsupported bytes are shown as
/// `db`; an unfinished instruction turns the rest of the line into `db`.
pub fn disassemble_line(bytes: &[u8], line_addr: u64) -> String {
    fn flush(data: &mut Vec<String>, parts: &mut Vec<String>) {
        if !data.is_empty() {
            parts.push(format!("db {}", data.join(", ")));
            data.clear();
        }
    }

    let (mut parts, mut data) = (Vec::new(), Vec::new());
    let mut pos = 0;
    while pos < bytes.len() {
        match decode(&bytes[pos..], line_addr.wrapping_add(pos as u64)) {
            Ok(instruction) => {
                flush(&mut data, &mut parts);
                pos += instruction.len;
                parts.push(instruction.to_string());
            }
            Err(error) => {
                let end = match error {
                    DecodeError::Truncated => bytes.len(),
                    DecodeError::Unknown => pos + 1,
                };
                data.extend(bytes[pos..end].iter().map(|b| format!("0x{b:02X}")));
                pos = end;
            }
        }
    }
    flush(&mut data, &mut parts);
    parts.join("; ")
}
