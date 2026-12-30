use crate::cpu::disassembler::{
    decode, Condition, DecodedInstruction, Mem, Mnemonic as M, Operand, Reg,
};
use crate::cpu::{RegId, Width};
use crate::editor::{BinaryDocument, LineStatus};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
/// Zero-based binary editor and generated Python line numbers.
pub struct PythonLineMapping {
    pub binary_line: usize,
    pub python_line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PythonTranslation {
    pub code: String,
    pub mappings: Vec<PythonLineMapping>,
}

#[derive(Default)]
struct Writer {
    result: PythonTranslation,
    line: usize,
}
impl Writer {
    fn emit(&mut self, depth: usize, text: impl AsRef<str>, source: Option<usize>) {
        for line in text.as_ref().lines() {
            if let Some(binary_line) = source {
                self.result.mappings.push(PythonLineMapping {
                    binary_line,
                    python_line: self.line,
                });
            }
            self.result.code.push_str(&"    ".repeat(depth));
            self.result.code.push_str(line);
            self.result.code.push('\n');
            self.line += 1;
        }
    }
}

struct Item {
    source: usize,
    address: u64,
    instruction: Option<DecodedInstruction>,
    note: String,
}

fn register(reg: RegId) -> String {
    reg.name(Width::Qword, false).to_ascii_lowercase()
}

fn address(mem: Mem, next: u64) -> String {
    let mut terms = Vec::new();
    if mem.rip_relative {
        terms.push(format!("0x{next:04x}"));
    }
    if let Some(base) = mem.base {
        terms.push(register(base));
    }
    if let Some((index, scale)) = mem.index {
        terms.push(if scale == 1 {
            register(index)
        } else {
            format!("{} * {scale}", register(index))
        });
    }
    if terms.is_empty() {
        return format!("{}", mem.disp);
    }
    let mut text = terms.join(" + ");
    if mem.disp > 0 {
        text.push_str(&format!(" + {}", mem.disp));
    }
    if mem.disp < 0 {
        text.push_str(&format!(" - {}", mem.disp.unsigned_abs()));
    }
    text
}

fn read(op: Operand, next: u64) -> String {
    match op {
        Operand::Reg(Reg { id, width, high }) => {
            let r = register(id);
            match (width, high) {
                (Width::Qword, _) => r,
                (_, true) => format!("(({r} >> 8) & 0xff)"),
                _ => format!("({r} & 0x{:x})", width.mask()),
            }
        }
        Operand::Mem(mem) if mem.width == Width::Byte => format!("ram[{}]", address(mem, next)),
        Operand::Mem(mem) => format!("read_mem({}, {})", address(mem, next), mem.width.bytes()),
        Operand::Imm { value, signed } => {
            if signed {
                (value as i64).to_string()
            } else {
                value.to_string()
            }
        }
        Operand::Rel(disp) => format!("0x{:04x}", next.wrapping_add_signed(disp)),
    }
}

fn write(op: Operand, value: &str, next: u64) -> String {
    match op {
        Operand::Reg(Reg { id, width, high }) => {
            let r = register(id);
            match (width, high) {
                (Width::Qword | Width::Dword, _) => {
                    if value
                        .parse::<u64>()
                        .is_ok_and(|number| number <= width.mask())
                    {
                        format!("{r} = {value}")
                    } else {
                        format!("{r} = ({value}) & 0x{:x}", width.mask())
                    }
                }
                (_, true) => format!("{r} = ({r} & ~0xff00) | (({value} & 0xff) << 8)"),
                _ => format!(
                    "{r} = ({r} & ~0x{:x}) | (({value}) & 0x{:x})",
                    width.mask(),
                    width.mask()
                ),
            }
        }
        Operand::Mem(mem) if mem.width == Width::Byte => {
            format!("ram[{}] = ({value}) & 0xff", address(mem, next))
        }
        Operand::Mem(mem) => format!(
            "write_mem({}, {}, {value})",
            address(mem, next),
            mem.width.bytes()
        ),
        _ => "raise RuntimeError('Invalid destination operand')".into(),
    }
}

fn target(inst: &DecodedInstruction) -> Option<u64> {
    match inst.operands.first()? {
        Operand::Rel(disp) => Some((inst.address + inst.len as u64).wrapping_add_signed(*disp)),
        _ => None,
    }
}

fn condition(c: Condition) -> &'static str {
    match c {
        Condition::O => "of",
        Condition::No => "not of",
        Condition::B => "cf",
        Condition::Ae => "not cf",
        Condition::E => "zf",
        Condition::Ne => "not zf",
        Condition::Be => "cf or zf",
        Condition::A => "not cf and not zf",
        Condition::S => "sf",
        Condition::Ns => "not sf",
        Condition::P => "pf",
        Condition::Np => "not pf",
        Condition::L => "sf != of",
        Condition::Ge => "sf == of",
        Condition::Le => "zf or sf != of",
        Condition::G => "not zf and sf == of",
    }
}

fn branch_condition(inst: &DecodedInstruction) -> &'static str {
    match inst.mnemonic {
        M::Jcc(c) => condition(c),
        M::Loop => "rcx != 0",
        M::Loope => "rcx != 0 and zf",
        M::Loopne => "rcx != 0 and not zf",
        _ => "True",
    }
}

fn is_loop(inst: &DecodedInstruction) -> bool {
    matches!(inst.mnemonic, M::Loop | M::Loope | M::Loopne)
}

fn items(doc: &BinaryDocument) -> Vec<Item> {
    let mut result = Vec::new();
    let program = doc.complete_program();
    let mut consumed = 0;
    for (source, line) in doc.parsed_lines().into_iter().enumerate() {
        let start = line.offset_bytes;
        let end = start + line.bytes.len();
        if line.status != LineStatus::Complete {
            result.push(Item {
                source,
                address: start as u64,
                instruction: None,
                note: if line.status == LineStatus::Empty {
                    "Empty binary line".into()
                } else {
                    "Incomplete byte; finish editing this line".into()
                },
            });
            continue;
        }
        if doc.lines()[source]
            .annotation
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("db ")
        {
            result.push(Item {
                source,
                address: start as u64,
                instruction: None,
                note: format!("Inline data: {}", line.hex()),
            });
            consumed = consumed.max(end);
            continue;
        }
        if consumed > start {
            result.push(Item {
                source,
                address: start as u64,
                instruction: None,
                note: "Continuation of instruction on preceding line".into(),
            });
        }
        let mut offset = consumed.max(start);
        while offset < end {
            let address = offset as u64;
            match decode(&program[offset..], address) {
                Ok(inst) => {
                    offset += inst.len;
                    result.push(Item {
                        source,
                        address,
                        instruction: Some(inst),
                        note: String::new(),
                    });
                }
                Err(_) => {
                    result.push(Item {
                        source,
                        address,
                        instruction: None,
                        note: format!("Undecodable byte 0x{:02x}", program[offset]),
                    });
                    offset += 1;
                }
            }
        }
        consumed = offset;
    }
    result
}

// The helpers retain x86 operand widths and the virtual RAM/VRAM representation.
const HELPERS: &str = r#"class VirtualVRAM:
    def __init__(self):
        self.mode = 0
        self.pixels = memoryview(ram)[0x8000:0xc000]

    def set_mode(self, mode):
        if mode not in (0, 1):
            raise RuntimeError("Unsupported video mode")
        self.mode = mode
        self.pixels[:] = bytes(len(self.pixels))

    def color_bytes(self, color):
        if self.mode == 1:
            return bytes([color & 0xff])
        return (color & 0xffffffff).to_bytes(4, 'big')

    def clear(self, color):
        pixel = self.color_bytes(color)
        self.pixels[:] = pixel * (len(self.pixels) // len(pixel))

    def plot(self, x, y, color):
        side = 128 if self.mode == 1 else 64
        if not (0 <= x < side and 0 <= y < side):
            return
        pixel = self.color_bytes(color)
        offset = (y * side + x) * len(pixel)
        self.pixels[offset:offset + len(pixel)] = pixel

vram = VirtualVRAM()

def memory_range(addr, size):
    if not (0 <= addr <= len(ram) and 0 <= size <= len(ram) - addr):
        raise RuntimeError("Memory access outside virtual RAM")

def read_mem(addr, size):
    memory_range(addr, size)
    return int.from_bytes(ram[addr:addr + size], 'little')

def write_mem(addr, size, value):
    memory_range(addr, size)
    ram[addr:addr + size] = (value & ((1 << (size * 8)) - 1)).to_bytes(size, 'little')

def signed(value, bits):
    value &= (1 << bits) - 1
    return value - (1 << bits) if value & (1 << (bits - 1)) else value

def flags(value, bits, carry=False, overflow=False):
    value &= (1 << bits) - 1
    return value == 0, bool(value & (1 << (bits - 1))), (value & 255).bit_count() % 2 == 0, carry, overflow

def shift(value, count, bits, operation, old_flags):
    mask = (1 << bits) - 1
    value &= mask
    count &= 63 if bits == 64 else 31
    if count == 0:
        return (value, *old_flags)
    msb = 1 << (bits - 1)
    turn = count % bits
    if operation == 'shl':
        result = (value << count) & mask
        carry = count <= bits and bool(value & (1 << (bits - count)))
        overflow = bool(result & msb) != carry
    elif operation == 'shr':
        result = value >> count
        carry = bool((value >> (count - 1)) & 1)
        overflow = bool(value & msb)
    elif operation == 'sar':
        result = signed(value, bits) >> count
        carry = bool((signed(value, bits) >> (count - 1)) & 1)
        overflow = False
    elif operation == 'rol':
        result = ((value << turn) | (value >> (bits - turn))) & mask
        carry = bool(result & 1)
        overflow = bool(result & msb) != carry
    else:
        result = ((value >> turn) | (value << (bits - turn))) & mask
        carry = bool(result & msb)
        overflow = carry != bool(result & (msb >> 1))
    result &= mask
    if operation in ('rol', 'ror'):
        return result, *old_flags[:3], carry, overflow
    return result, *flags(result, bits, carry, overflow)

"#;

fn emit_instruction(w: &mut Writer, item: &Item, depth: usize) {
    let Some(inst) = &item.instruction else {
        w.emit(depth, format!("# {}", item.note), Some(item.source));
        return;
    };
    let next = inst.address + inst.len as u64;
    let a = inst.operands.first().copied();
    let b = inst.operands.get(1).copied();
    let x = a.map(|op| read(op, next)).unwrap_or_default();
    let y = b.map(|op| read(op, next)).unwrap_or_default();
    let bits = inst.width.bits();
    let mask = inst.width.mask();
    let mut emit = |text: String| w.emit(depth, text, Some(item.source));
    let assign = |value: &str| write(a.expect("decoded destination"), value, next);
    match inst.mnemonic {
        M::Mov | M::Movzx | M::Movsx | M::Movsxd | M::Lea => {
            let value = match inst.mnemonic {
                M::Lea => match b {
                    Some(Operand::Mem(mem)) => address(mem, next),
                    _ => y,
                },
                M::Movsx | M::Movsxd => {
                    let source_bits = match b {
                        Some(Operand::Reg(reg)) => reg.width.bits(),
                        Some(Operand::Mem(mem)) => mem.width.bits(),
                        _ => bits,
                    };
                    format!("signed({y}, {source_bits})")
                }
                _ => y,
            };
            emit(assign(&value));
        }
        M::Xchg => {
            emit(format!("tmp = {x}"));
            emit(assign(&y));
            emit(write(b.expect("decoded exchange operand"), "tmp", next));
        }
        M::Push => {
            emit(format!("stack.append({x})"));
            emit(format!("rsp -= {}", inst.width.bytes()));
            emit(format!("write_mem(rsp, {}, stack[-1])", inst.width.bytes()));
        }
        M::Pop => {
            emit(format!("value = read_mem(rsp, {})", inst.width.bytes()));
            emit("if stack:\n    stack.pop()".into());
            emit(format!("rsp += {}", inst.width.bytes()));
            emit(assign("value"));
        }
        M::Shl | M::Shr | M::Sar | M::Rol | M::Ror => {
            let name = match inst.mnemonic {
                M::Shl => "shl",
                M::Shr => "shr",
                M::Sar => "sar",
                M::Rol => "rol",
                M::Ror => "ror",
                _ => unreachable!(),
            };
            emit(format!("result, zf, sf, pf, cf, of = shift({x}, {y}, {bits}, '{name}', (zf, sf, pf, cf, of))"));
            if matches!(
                a,
                Some(Operand::Reg(Reg {
                    width: Width::Qword | Width::Dword,
                    ..
                }))
            ) && matches!(inst.mnemonic, M::Shl | M::Shr)
            {
                let reg = match a.unwrap() {
                    Operand::Reg(reg) => register(reg.id),
                    _ => unreachable!(),
                };
                let operator = if inst.mnemonic == M::Shl {
                    "<<="
                } else {
                    ">>="
                };
                // The low-width input must be masked before a right shift.
                emit(format!("{reg} &= 0x{mask:x}"));
                let limit = if bits == 64 { 63 } else { 31 };
                let count = if let Some(Operand::Imm { value, .. }) = b {
                    (value & limit).to_string()
                } else {
                    format!("({y} & {limit})")
                };
                emit(format!("{reg} {operator} {count}"));
                emit(format!("{reg} &= 0x{mask:x}"));
            } else {
                emit(assign("result"));
            }
        }
        M::Add
        | M::Adc
        | M::Sub
        | M::Sbb
        | M::Cmp
        | M::Inc
        | M::Dec
        | M::Neg
        | M::And
        | M::Or
        | M::Xor
        | M::Test
        | M::Not => {
            let operation = inst.mnemonic;
            if operation == M::Not {
                emit(assign(&format!("~{x}")));
                return;
            }
            let rhs = if matches!(operation, M::Inc | M::Dec) {
                "1".into()
            } else {
                y
            };
            let signed_rhs = if matches!(operation, M::Adc | M::Sbb) {
                format!("(signed({rhs}, {bits}) + int(cf))")
            } else {
                format!("signed({rhs}, {bits})")
            };
            let display_rhs = rhs.clone();
            let rhs = if matches!(operation, M::Adc | M::Sbb) {
                format!("(({rhs}) & 0x{mask:x}) + int(cf)")
            } else {
                rhs
            };
            let rhs = if matches!(operation, M::Adc | M::Sbb) {
                format!("({rhs})")
            } else if matches!(operation, M::Add | M::Sub | M::Cmp) {
                format!("({rhs} & 0x{mask:x})")
            } else {
                rhs
            };
            let add = matches!(operation, M::Add | M::Adc | M::Inc);
            let sub = matches!(operation, M::Sub | M::Sbb | M::Cmp | M::Dec | M::Neg);
            let expression = match operation {
                M::Add | M::Adc | M::Inc => format!("{x} + {rhs}"),
                M::Sub | M::Sbb | M::Cmp | M::Dec => format!("{x} - {rhs}"),
                M::Neg => format!("-{x}"),
                M::And | M::Test => format!("{x} & {rhs}"),
                M::Or => format!("{x} | {rhs}"),
                M::Xor if a == b => "0".into(),
                M::Xor => format!("{x} ^ {rhs}"),
                _ => unreachable!(),
            };
            emit(format!("result = {expression}"));
            let carry = if matches!(operation, M::Inc | M::Dec) {
                "cf".into()
            } else if add {
                format!("result > 0x{mask:x}")
            } else if sub {
                "result < 0".into()
            } else {
                "False".into()
            };
            let overflow = if add {
                format!("not (-(1 << ({bits}-1)) <= signed({x}, {bits}) + {signed_rhs} < (1 << ({bits}-1)))")
            } else if operation == M::Neg {
                format!("{x} == (1 << ({bits}-1))")
            } else if sub {
                format!("not (-(1 << ({bits}-1)) <= signed({x}, {bits}) - {signed_rhs} < (1 << ({bits}-1)))")
            } else {
                "False".into()
            };
            emit(format!(
                "zf, sf, pf, cf, of = flags(result, {bits}, {carry}, {overflow})"
            ));
            if !matches!(operation, M::Cmp | M::Test) {
                if matches!(
                    a,
                    Some(Operand::Reg(Reg {
                        width: Width::Qword | Width::Dword,
                        ..
                    }))
                ) && matches!(
                    operation,
                    M::Add | M::Inc | M::Sub | M::Dec | M::And | M::Or | M::Xor
                ) {
                    let reg = match a.unwrap() {
                        Operand::Reg(reg) => register(reg.id),
                        _ => unreachable!(),
                    };
                    if operation == M::Xor && a == b {
                        emit(format!("{reg} = 0"));
                    } else {
                        let operator = match operation {
                            M::Add | M::Inc => "+=",
                            M::Sub | M::Dec => "-=",
                            M::And => "&=",
                            M::Or => "|=",
                            M::Xor => "^=",
                            _ => unreachable!(),
                        };
                        emit(format!("{reg} {operator} {display_rhs}"));
                        emit(format!("{reg} &= 0x{mask:x}"));
                    }
                } else {
                    emit(assign("result"));
                }
            }
        }
        M::Imul | M::Mul => {
            if inst.operands.len() >= 2 {
                let left = if inst.operands.len() == 3 { y } else { x };
                let right = if let Some(&op) = inst.operands.get(2) {
                    read(op, next)
                } else {
                    read(b.unwrap(), next)
                };
                emit(format!(
                    "full = signed({left}, {bits}) * signed({right}, {bits})"
                ));
                emit(format!("result = full & 0x{mask:x}"));
                emit(format!("cf = of = signed(result, {bits}) != full"));
                emit(format!(
                    "zf, sf, pf, cf, of = flags(result, {bits}, cf, of)"
                ));
                emit(assign("result"));
            } else {
                emit(format!(
                    "full = {} * {}",
                    if inst.mnemonic == M::Imul {
                        format!("signed(rax, {bits})")
                    } else {
                        format!("(rax & 0x{mask:x})")
                    },
                    if inst.mnemonic == M::Imul {
                        format!("signed({x}, {bits})")
                    } else {
                        x
                    }
                ));
                emit(format!("result = full & 0x{mask:x}"));
                let overflow = if inst.mnemonic == M::Imul {
                    format!("signed(result, {bits}) != full")
                } else {
                    format!("full >> {bits} != 0")
                };
                emit(format!("cf = of = {overflow}"));
                if inst.width == Width::Byte {
                    emit(write(
                        Operand::Reg(Reg {
                            id: RegId::Rax,
                            width: Width::Word,
                            high: false,
                        }),
                        "full",
                        next,
                    ));
                } else {
                    emit(write(
                        Operand::Reg(Reg {
                            id: RegId::Rax,
                            width: inst.width,
                            high: false,
                        }),
                        "result",
                        next,
                    ));
                    emit(write(
                        Operand::Reg(Reg {
                            id: RegId::Rdx,
                            width: inst.width,
                            high: false,
                        }),
                        &format!("full >> {bits}"),
                        next,
                    ));
                }
            }
        }
        M::Div | M::Idiv => {
            if inst.width == Width::Byte {
                emit("dividend = rax & 0xffff".into());
            } else {
                emit(format!(
                    "dividend = ((rdx & 0x{mask:x}) << {bits}) | (rax & 0x{mask:x})"
                ));
            }
            if inst.mnemonic == M::Idiv {
                emit(format!("dividend = signed(dividend, {})", bits * 2));
                emit(format!("divisor = signed({x}, {bits})"));
                emit("quotient = abs(dividend) // abs(divisor) * (-1 if (dividend < 0) != (divisor < 0) else 1)".into());
                emit("remainder = dividend - quotient * divisor".into());
                emit(format!("if quotient != signed(quotient, {bits}):\n    raise OverflowError('Integer divide overflow')"));
            } else {
                emit(format!("quotient, remainder = divmod(dividend, {x})"));
                emit(format!(
                    "if quotient > 0x{mask:x}:\n    raise OverflowError('Integer divide overflow')"
                ));
            }
            if inst.width == Width::Byte {
                emit(write(
                    Operand::Reg(Reg {
                        id: RegId::Rax,
                        width: Width::Word,
                        high: false,
                    }),
                    "((remainder & 0xff) << 8) | (quotient & 0xff)",
                    next,
                ));
            } else {
                emit(write(
                    Operand::Reg(Reg {
                        id: RegId::Rax,
                        width: inst.width,
                        high: false,
                    }),
                    "quotient",
                    next,
                ));
                emit(write(
                    Operand::Reg(Reg {
                        id: RegId::Rdx,
                        width: inst.width,
                        high: false,
                    }),
                    "remainder",
                    next,
                ));
            }
        }
        M::Syscall => {
            emit(format!("rcx = 0x{next:04x}"));
            emit("r11 = 2 | int(cf) | (int(pf) << 2) | (int(zf) << 6) | (int(sf) << 7) | (int(df) << 10) | (int(of) << 11)".into());
            emit("if rax == 1:\n    print(ram[rsi : rsi + rdx].decode(errors='replace'), end='')\n    rax = rdx\nelif rax == 0:\n    data = (input() + '\\n').encode()[:rdx]\n    ram[rsi : rsi + len(data)] = data\n    rax = len(data)\nelif rax == 60:\n    sys.exit(rdi)\nelse:\n    raise RuntimeError(f'Unsupported syscall {rax}')".into());
        }
        M::Int => {
            emit(format!("if {x} == 0x10:\n    if ((rax >> 8) & 0xff) == 0x0c:\n        vram.plot(x=rcx & 0xffff, y=rdx & 0xffff, color=(rax & 0xff) if vram.mode == 1 else (rbx & 0xffffffff))\n    elif ((rax >> 8) & 0xff) == 0:\n        vram.set_mode(rax & 0xff)\n    elif ((rax >> 8) & 0xff) == 6:\n        vram.clear((rax & 0xff) if vram.mode == 1 else (rbx & 0xffffffff))\n    else:\n        raise RuntimeError('Unsupported video interrupt')\nelse:\n    raise RuntimeError('Unsupported interrupt')"));
        }
        M::Clc => emit("cf = False".into()),
        M::Stc => emit("cf = True".into()),
        M::Cld => emit("df = False".into()),
        M::Std => emit("df = True".into()),
        M::SignExtendA => emit(write(
            Operand::Reg(Reg {
                id: RegId::Rax,
                width: inst.width,
                high: false,
            }),
            &format!("signed(rax, {})", bits / 2),
            next,
        )),
        M::SignExtendD => emit(write(
            Operand::Reg(Reg {
                id: RegId::Rdx,
                width: inst.width,
                high: false,
            }),
            &format!("0x{mask:x} if signed(rax, {bits}) < 0 else 0"),
            next,
        )),
        M::Ret | M::Hlt => emit("return rax".into()),
        M::Nop => emit("pass  # nop".into()),
        M::Jmp | M::Jcc(_) | M::Loop | M::Loope | M::Loopne | M::Call => {
            unreachable!("emitted by control flow")
        }
    }
}

/// Structured backward branches become nested Python loops. Other control flow
/// uses an explicit program counter so arbitrary forward/backward branches retain targets.
pub fn decompile(doc: &BinaryDocument) -> PythonTranslation {
    let items = items(doc);
    let program = doc.complete_program();
    let mut w = Writer::default();
    w.emit(
        0,
        "# x86-64 to Python 3 — virtual machine translation",
        None,
    );
    w.emit(0, "import sys\n\nram = bytearray(65536)\nstack = []", None);
    let registers = RegId::ALL.into_iter().map(register).collect::<Vec<_>>();
    w.emit(0, format!("{} = 0", registers.join(" = ")), None);
    w.emit(
        0,
        "rsp = 0xfff0\nzf = sf = pf = cf = of = df = False\nhalted = False\nreturn_address = 0",
        None,
    );
    let calls: BTreeSet<_> = items
        .iter()
        .filter_map(|i| i.instruction.as_ref())
        .filter(|i| i.mnemonic == M::Call)
        .filter_map(target)
        .collect();
    let addresses: BTreeMap<_, _> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.instruction.is_some())
        .map(|(n, i)| (i.address, n))
        .collect();
    let mut loops = BTreeMap::new();
    let mut structured = true;
    for (end, item) in items.iter().enumerate() {
        let Some(inst) = &item.instruction else {
            continue;
        };
        if matches!(inst.mnemonic, M::Jcc(_) | M::Loop | M::Loope | M::Loopne) {
            match target(inst).and_then(|t| addresses.get(&t).copied()) {
                Some(start) if start < end && !loops.contains_key(&start) => {
                    loops.insert(start, end);
                }
                _ => structured = false,
            }
        } else if matches!(inst.mnemonic, M::Call | M::Jmp) {
            structured = false;
        }
    }
    for (&start, &end) in &loops {
        if loops
            .range((start + 1)..end)
            .any(|(_, &other_end)| other_end > end)
        {
            structured = false;
        }
    }
    for address in &calls {
        w.emit(
            0,
            format!("def fn_0x{address:04x}():\n    return run(0x{address:04x})"),
            None,
        );
    }
    w.emit(0, "def run(start=0):", None);
    w.emit(1, format!("global {}", registers.join(", ")), None);
    w.emit(
        1,
        "global zf, sf, pf, cf, of, df, halted, return_address",
        None,
    );
    if structured {
        let mut active = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let source = Some(item.source);
            if let Some(&end) = loops.get(&index) {
                w.emit(1 + active.len(), "while True:", source);
                active.push(end);
            }
            if active.last() == Some(&index) {
                let inst = item.instruction.as_ref().unwrap();
                if is_loop(inst) {
                    w.emit(
                        1 + active.len(),
                        "rcx = (rcx - 1) & 0xffffffffffffffff",
                        source,
                    );
                }
                w.emit(
                    1 + active.len(),
                    format!("if not ({}):\n    break", branch_condition(inst)),
                    source,
                );
                active.pop();
            } else {
                emit_instruction(&mut w, item, 1 + active.len());
            }
        }
    } else {
        w.emit(1, "pc = start\nwhile True:", None);
        for item in &items {
            let Some(inst) = &item.instruction else {
                w.emit(2, format!("# {}", item.note), Some(item.source));
                continue;
            };
            let source = Some(item.source);
            w.emit(
                2,
                format!("if pc == 0x{:04x}:  # {}", item.address, inst),
                source,
            );
            let next = item.address + inst.len as u64;
            let destination = inst
                .operands
                .first()
                .map(|op| read(*op, next))
                .unwrap_or_default();
            match inst.mnemonic {
                M::Jmp => w.emit(3, format!("pc = {destination}"), source),
                M::Jcc(_) | M::Loop | M::Loope | M::Loopne => {
                    if is_loop(inst) {
                        w.emit(3, "rcx = (rcx - 1) & 0xffffffffffffffff", source);
                    }
                    w.emit(
                        3,
                        format!(
                            "pc = {destination} if {} else 0x{next:04x}",
                            branch_condition(inst)
                        ),
                        source,
                    );
                }
                M::Call => {
                    w.emit(3, format!("destination = {destination}"), source);
                    w.emit(
                        3,
                        format!(
                            "rsp -= 8\nstack.append(0x{next:04x})\nwrite_mem(rsp, 8, stack[-1])"
                        ),
                        source,
                    );
                    if let Some(target) = target(inst) {
                        w.emit(3, format!("fn_0x{target:04x}()"), source);
                    } else {
                        w.emit(3, "run(destination)", source);
                    }
                    w.emit(3, "if halted:\n    return rax\npc = return_address", source);
                }
                M::Ret => {
                    w.emit(3, "if rsp == 0xfff0:\n    halted = True\n    return rax\nreturn_address = read_mem(rsp, 8)", source);
                    let adjustment = inst
                        .operands
                        .first()
                        .map(|op| read(*op, next))
                        .unwrap_or_else(|| "0".into());
                    w.emit(
                        3,
                        format!("rsp += 8 + {adjustment}\nif stack:\n    stack.pop()\nreturn rax"),
                        source,
                    );
                }
                M::Hlt => w.emit(3, "halted = True\nreturn rax", source),
                _ => {
                    emit_instruction(&mut w, item, 3);
                    if !matches!(inst.mnemonic, M::Ret | M::Hlt) {
                        w.emit(3, format!("pc = 0x{next:04x}"), source);
                    }
                }
            }
            if !matches!(inst.mnemonic, M::Ret | M::Hlt) {
                w.emit(3, "continue", source);
            }
        }
        w.emit(2, "raise RuntimeError(f'No instruction at 0x{pc:x}')", None);
    }
    w.emit(1, "return rax", None);
    w.emit(0, "\n# Virtual machine support", None);
    w.emit(0, HELPERS, None);
    w.emit(0, format!("ram[:{}] = bytes.fromhex(", program.len()), None);
    for chunk in program.chunks(24) {
        let hex = chunk
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        w.emit(1, format!("'{hex} '"), None);
    }
    if program.is_empty() {
        w.emit(1, "''", None);
    }
    w.emit(0, ")", None);
    w.emit(0, "if __name__ == '__main__':\n    run()", None);
    w.result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::templates;
    #[test]
    fn counter_has_structured_loop_and_mappings() {
        let result = decompile(&templates::counter_loop());
        assert!(result.code.contains("while True:"));
        assert!(result.code.contains("rax += 1"));
        assert!(result.code.contains("rcx -= 1"));
        assert!(result.code.contains("if not (not zf):"));
        assert!(result.mappings.iter().any(|m| m.binary_line == 4));
        assert!(result
            .mappings
            .iter()
            .all(|m| m.python_line < result.code.lines().count()));
    }
    #[test]
    fn hello_and_gradient_translate_io_and_memory() {
        let hello = decompile(&templates::hello_console());
        assert!(hello.code.contains("print(ram[rsi : rsi + rdx].decode"));
        assert!(hello.code.contains("sys.exit(rdi)"));
        let gradient = decompile(&templates::pixel_gradient());
        assert!(gradient.code.matches("while True:").count() >= 2);
        assert!(gradient.code.contains("vram.plot("));
        assert!(gradient.code.contains("ram[rdi] ="));
    }
    #[test]
    fn split_instruction_and_forward_call_have_valid_targets() {
        use crate::editor::BinaryLine;
        let split = BinaryDocument::from_lines(vec![
            BinaryLine::from_bytes(&[0x48, 0xc7], ""),
            BinaryLine::from_bytes(&[0xc0, 5, 0, 0, 0], ""),
        ]);
        let split = decompile(&split);
        assert!(split.code.contains("rax = 5"));
        assert!(split.code.contains("Continuation of instruction"));
        assert!(split.mappings.iter().any(|m| m.binary_line == 1));
        let call = BinaryDocument::from_lines(vec![
            BinaryLine::from_bytes(&[0xe8, 1, 0, 0, 0], ""),
            BinaryLine::from_bytes(&[0xf4], ""),
            BinaryLine::from_bytes(&[0x48, 0xff, 0xc0], ""),
            BinaryLine::from_bytes(&[0xc3], ""),
        ]);
        let call = decompile(&call);
        assert!(call.code.contains("fn_0x0006()"));
        assert!(call.code.contains("return_address = read_mem(rsp, 8)"));
        assert!(call.code.contains("return rax"));
    }

    #[test]
    fn incomplete_lines_are_mapped_without_invalid_python() {
        let doc = BinaryDocument::from_lines(vec![
            crate::editor::BinaryLine::from_bits("101", "").unwrap()
        ]);
        let translated = decompile(&doc);
        assert!(translated.code.contains("# Incomplete byte"));
        assert!(translated.mappings.iter().any(|m| m.binary_line == 0));
    }
}
