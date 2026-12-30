use super::{TranslationError, VM_RAM_SIZE};
use crate::cpu::{
    disassembler::{decode_with_layout, DecodedInstruction, InstructionLayout, Mnemonic, Operand},
    RegId, Width,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug)]
struct Instruction {
    decoded: DecodedInstruction,
    fields: InstructionLayout,
    output_len: usize,
    widened: bool,
}

fn write_rax(previous: Option<u64>, width: Width, high: bool, value: u64) -> Option<u64> {
    let mask = width.mask();
    match width {
        Width::Qword | Width::Dword => Some(value & mask),
        _ if high => previous.map(|old| (old & !0xff00) | ((value & 0xff) << 8)),
        _ => previous.map(|old| (old & !mask) | (value & mask)),
    }
}

fn rax_after(inst: &DecodedInstruction, previous: Option<u64>) -> Option<u64> {
    use Mnemonic::*;
    if matches!(inst.mnemonic, Syscall | Mul | Div | Idiv | SignExtendA)
        || (inst.mnemonic == Imul && inst.operands.len() == 1)
    {
        return None;
    }
    if matches!(
        inst.mnemonic,
        Cmp | Test
            | Push
            | Jmp
            | Jcc(_)
            | Loop
            | Loope
            | Loopne
            | Call
            | Ret
            | Nop
            | Hlt
            | Int
            | Clc
            | Stc
            | Cld
            | Std
            | SignExtendD
    ) {
        return previous;
    }
    if inst.mnemonic == Xchg
        && inst
            .operands
            .iter()
            .any(|operand| matches!(operand, Operand::Reg(reg) if reg.id == RegId::Rax))
    {
        return None;
    }
    let Some(Operand::Reg(reg)) = inst.operands.first() else {
        return previous;
    };
    if reg.id != RegId::Rax {
        return previous;
    }
    let known = |operand: &Operand| match operand {
        Operand::Imm { value, .. } => Some(*value),
        Operand::Reg(source) if source.id == RegId::Rax => previous.map(|value| {
            if source.high {
                (value >> 8) & 0xff
            } else {
                value & source.width.mask()
            }
        }),
        _ => None,
    };
    let rhs = inst.operands.get(1).and_then(known);
    let lhs = previous.map(|value| {
        if reg.high {
            (value >> 8) & 0xff
        } else {
            value & reg.width.mask()
        }
    });
    let value = match inst.mnemonic {
        Mov | Movzx => rhs,
        Movsx | Movsxd => {
            let source_width = match inst.operands.get(1) {
                Some(Operand::Reg(source)) => source.width,
                Some(Operand::Mem(source)) => source.width,
                _ => reg.width,
            };
            rhs.map(|value| source_width.sign_extend(value) as u64)
        }
        Xor | Sub if inst.operands.get(1) == inst.operands.first() => Some(0),
        Add => Some(lhs?.wrapping_add(rhs?)),
        Sub => Some(lhs?.wrapping_sub(rhs?)),
        Inc => Some(lhs?.wrapping_add(1)),
        Dec => Some(lhs?.wrapping_sub(1)),
        Neg => Some(lhs?.wrapping_neg()),
        Not => Some(!lhs?),
        And => Some(lhs? & rhs?),
        Or => Some(lhs? | rhs?),
        Xor => Some(lhs? ^ rhs?),
        Shl => {
            Some(lhs?.wrapping_shl((rhs? as u32) & if reg.width == Width::Qword { 63 } else { 31 }))
        }
        Shr => {
            Some(lhs?.wrapping_shr((rhs? as u32) & if reg.width == Width::Qword { 63 } else { 31 }))
        }
        Sar => Some(
            (reg.width.sign_extend(lhs?)
                >> ((rhs? as u32) & if reg.width == Width::Qword { 63 } else { 31 }))
                as u64,
        ),
        _ => None,
    }?;
    write_rax(previous, reg.width, reg.high, value)
}

fn branch_target(inst: &DecodedInstruction) -> Option<i64> {
    match inst.operands.first() {
        Some(Operand::Rel(disp)) => Some(inst.address as i64 + inst.len as i64 + disp),
        _ => None,
    }
}

/// Follow explicit control-flow edges rather than searching for byte patterns.
/// RAX constants are merged at joins so a known sys_exit terminates a path.
fn discover(code: &[u8]) -> Result<BTreeMap<usize, Instruction>, TranslationError> {
    let mut instructions = BTreeMap::<usize, Instruction>::new();
    let mut incoming = BTreeMap::<usize, Option<u64>>::new();
    let mut work = VecDeque::from([(0usize, Some(0))]);
    while let Some((offset, value)) = work.pop_front() {
        if offset >= code.len() {
            continue;
        }
        let merged = match incoming.get(&offset) {
            None => value,
            Some(old) if *old == value => continue,
            Some(None) => continue,
            Some(_) => None,
        };
        incoming.insert(offset, merged);
        if let Some((&start, previous)) = instructions.range(..offset).next_back() {
            if start + previous.decoded.len > offset {
                return Err(TranslationError::OverlappingInstruction(offset));
            }
        }
        let instruction = if let Some(existing) = instructions.get(&offset) {
            existing.clone()
        } else {
            let (decoded, fields) = decode_with_layout(&code[offset..], offset as u64)
                .map_err(|_| TranslationError::InvalidInstruction(offset))?;
            if instructions
                .range(offset + 1..offset + decoded.len)
                .next()
                .is_some()
            {
                return Err(TranslationError::OverlappingInstruction(offset));
            }
            let output_len = if decoded.mnemonic == Mnemonic::Syscall {
                5
            } else {
                decoded.len
            };
            let inst = Instruction {
                decoded,
                fields,
                output_len,
                widened: false,
            };
            instructions.insert(offset, inst.clone());
            inst
        };
        let inst = &instruction.decoded;
        let next = offset + inst.len;
        let after = rax_after(inst, merged);
        let mut add_target = |state| {
            if let Some(target) =
                branch_target(inst).and_then(|target| usize::try_from(target).ok())
            {
                work.push_back((target, state));
            }
        };
        use Mnemonic::*;
        match inst.mnemonic {
            Ret | Hlt => {}
            Syscall if merged == Some(60) => {}
            Jmp => add_target(after),
            Jcc(_) | Loop | Loope | Loopne => {
                add_target(after);
                work.push_back((next, after));
            }
            Call => {
                add_target(merged);
                work.push_back((next, None));
            }
            _ => work.push_back((next, after)),
        }
    }
    Ok(instructions)
}

fn positions(code_len: usize, instructions: &BTreeMap<usize, Instruction>) -> Vec<usize> {
    let mut position = vec![0; code_len + 1];
    let mut old = 0;
    let mut new = 0;
    while old < code_len {
        position[old] = new;
        if let Some(inst) = instructions.get(&old) {
            for byte in 1..inst.decoded.len {
                position[old + byte] = new + byte.min(inst.output_len - 1);
            }
            old += inst.decoded.len;
            new += inst.output_len;
        } else {
            old += 1;
            new += 1;
        }
    }
    position[code_len] = new;
    position
}

fn widened_len(mnemonic: Mnemonic) -> usize {
    match mnemonic {
        Mnemonic::Jcc(_) => 6,
        Mnemonic::Jmp | Mnemonic::Call => 5,
        Mnemonic::Loop | Mnemonic::Loope | Mnemonic::Loopne => 9,
        _ => unreachable!("relative control flow"),
    }
}

#[derive(Clone, Debug)]
pub struct WindowsTranslation {
    pub bytes: Vec<u8>,
    /// Original byte offsets mapped to relocated user-code byte offsets.
    pub offsets: Vec<usize>,
    /// Original and relocated positions of each translated syscall.
    pub syscalls: Vec<(usize, usize)>,
}

pub fn translated_size(code: &[u8]) -> Result<usize, TranslationError> {
    Ok(plan(code)?.1[code.len()])
}

fn plan(code: &[u8]) -> Result<(BTreeMap<usize, Instruction>, Vec<usize>), TranslationError> {
    if code.len() > VM_RAM_SIZE as usize {
        return Err(TranslationError::ProgramTooLarge(code.len()));
    }
    let mut instructions = discover(code)?;
    loop {
        let map = positions(code.len(), &instructions);
        let mut changed = false;
        for (&offset, inst) in instructions.iter_mut() {
            let Some((_, 1)) = inst.fields.relative_displacement else {
                continue;
            };
            let Some(target) = branch_target(&inst.decoded) else {
                continue;
            };
            let target = usize::try_from(target)
                .ok()
                .filter(|&target| target <= code.len())
                .ok_or(TranslationError::InvalidBranch(offset))?;
            let displacement = map[target] as i64 - (map[offset] + inst.output_len) as i64;
            if !inst.widened && i8::try_from(displacement).is_err() {
                inst.widened = true;
                inst.output_len = widened_len(inst.decoded.mnemonic);
                changed = true;
            }
        }
        if !changed {
            return Ok((instructions, map));
        }
    }
}

fn signed32(value: i64, offset: usize) -> Result<[u8; 4], TranslationError> {
    Ok(i32::try_from(value)
        .map_err(|_| TranslationError::Displacement(offset))?
        .to_le_bytes())
}

pub fn translate_syscalls_for_windows(
    code: &[u8],
    user_rva: u32,
    dispatcher_rva: u32,
    data_rva: u32,
) -> Result<WindowsTranslation, TranslationError> {
    let (instructions, map) = plan(code)?;
    let mut bytes = Vec::with_capacity(map[code.len()]);
    let mut syscalls = Vec::new();
    let mut offset = 0;
    while offset < code.len() {
        let Some(inst) = instructions.get(&offset) else {
            bytes.push(code[offset]);
            offset += 1;
            continue;
        };
        let decoded = &inst.decoded;
        let next = offset + decoded.len;
        let output_next = i64::from(user_rva) + (map[offset] + inst.output_len) as i64;
        let mut output = code[offset..next].to_vec();
        if decoded.mnemonic == Mnemonic::Syscall {
            syscalls.push((offset, map[offset]));
            output.clear();
            output.push(0xE8);
            output.extend_from_slice(&signed32(i64::from(dispatcher_rva) - output_next, offset)?);
        } else if let Some((position, width)) = inst.fields.relative_displacement {
            let target = branch_target(decoded)
                .and_then(|target| usize::try_from(target).ok())
                .filter(|&target| target <= code.len())
                .ok_or(TranslationError::InvalidBranch(offset))?;
            let displacement = i64::from(user_rva) + map[target] as i64 - output_next;
            if inst.widened {
                output.clear();
                use Mnemonic::*;
                match decoded.mnemonic {
                    Jmp => output.push(0xE9),
                    Jcc(condition) => output.extend_from_slice(&[0x0F, 0x80 + condition as u8]),
                    Loop | Loope | Loopne => {
                        let opcode = match decoded.mnemonic {
                            Loop => 0xE2,
                            Loope => 0xE1,
                            _ => 0xE0,
                        };
                        // Taken: reach near JMP. Not taken: short JMP skips it.
                        output.extend_from_slice(&[opcode, 2, 0xEB, 5, 0xE9]);
                    }
                    Call => output.push(0xE8),
                    _ => unreachable!("relative control flow"),
                }
                output.extend_from_slice(&signed32(displacement, offset)?);
            } else if width == 1 {
                output[position] = i8::try_from(displacement)
                    .map_err(|_| TranslationError::Displacement(offset))?
                    as u8;
            } else {
                output[position..position + 4].copy_from_slice(&signed32(displacement, offset)?);
            }
        } else if let Some(position) = inst.fields.rip_displacement {
            let displacement = decoded
                .operands
                .iter()
                .find_map(|operand| match operand {
                    Operand::Mem(mem) if mem.rip_relative => Some(mem.disp),
                    _ => None,
                })
                .expect("decoder reports the RIP operand");
            let target = next as i64 + displacement;
            let target = usize::try_from(target)
                .ok()
                .filter(|&target| target < VM_RAM_SIZE as usize)
                .ok_or(TranslationError::InvalidMemory(offset))?;
            let target_rva = if target < code.len() {
                i64::from(user_rva) + map[target] as i64
            } else {
                i64::from(data_rva) + target as i64
            };
            output[position..position + 4]
                .copy_from_slice(&signed32(target_rva - output_next, offset)?);
        }
        debug_assert_eq!(output.len(), inst.output_len);
        bytes.extend_from_slice(&output);
        offset = next;
    }
    Ok(WindowsTranslation {
        bytes,
        offsets: map,
        syscalls,
    })
}

pub(crate) fn reachable_instructions(code: &[u8]) -> Vec<DecodedInstruction> {
    if code.len() > VM_RAM_SIZE as usize {
        return Vec::new();
    }
    discover(code)
        .unwrap_or_default()
        .into_values()
        .map(|inst| inst.decoded)
        .collect()
}
