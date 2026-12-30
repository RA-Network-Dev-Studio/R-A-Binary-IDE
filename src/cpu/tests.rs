use super::debugger::{stack_slots, HISTORY_CAPACITY};
use super::disassembler::{decode, disassemble_line};
use super::emulator::{CpuEmulator, CpuFault, StepOutcome, SyscallEvent, STACK_TOP};
use super::registers::{RegId, Width};

fn dis(bytes: &[u8]) -> String {
    disassemble_line(bytes, 0)
}

/// Runs until the program stops, returning what it wrote to stdout.
fn run(code: &[u8]) -> (CpuEmulator, Vec<u8>, StepOutcome) {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(code).unwrap();
    let mut out = Vec::new();
    for _ in 0..100_000 {
        match cpu.step() {
            StepOutcome::Executed => {}
            StepOutcome::Syscall(SyscallEvent::Write { data, .. }) => out.extend(data),
            StepOutcome::Syscall(_) => {}
            stop => return (cpu, out, stop),
        }
    }
    panic!("program did not stop");
}

#[test]
fn disassembles_core_instructions() {
    for (bytes, text) in [
        (&[0x48, 0xC7, 0xC2, 0x00, 0x00, 0x00, 0x80][..], "MOV RDX, -2147483648"),
        (&[0x48, 0xB8, 1, 0, 0, 0, 0, 0, 0, 0x80], "MOV RAX, 0x8000000000000001"),
        (&[0xB8, 0x01, 0x00, 0x00, 0x00], "MOV EAX, 1"),
        (&[0x66, 0xB8, 0x34, 0x12], "MOV AX, 0x1234"),
        (&[0xC6, 0x07, 0x41], "MOV BYTE PTR [RDI], 65"),
        (&[0x88, 0x07], "MOV [RDI], AL"),
        (&[0x88, 0xE0], "MOV AL, AH"),
        (&[0x40, 0x88, 0xE0], "MOV AL, SPL"),
        (&[0x48, 0x89, 0xE5], "MOV RBP, RSP"),
        (&[0x4D, 0x89, 0xC8], "MOV R8, R9"),
        (&[0x48, 0x8D, 0x35, 0x10, 0, 0, 0], "LEA RSI, [RIP+16]"),
        (&[0x8B, 0x44, 0x8B, 0xF8], "MOV EAX, [RBX+RCX*4-8]"),
        (&[0x8B, 0x04, 0x25, 0x00, 0x10, 0, 0], "MOV EAX, [0x1000]"),
        (&[0x0F, 0xB6, 0x07], "MOVZX EAX, BYTE PTR [RDI]"),
        (&[0x48, 0x63, 0xC8], "MOVSXD RCX, EAX"),
        (&[0x48, 0x83, 0xEC, 0x20], "SUB RSP, 32"),
        (&[0x48, 0xF7, 0xF3], "DIV RBX"),
        (&[0xD1, 0xE0], "SHL EAX, 1"),
        (&[0x41, 0x50], "PUSH R8"),
        (&[0x6A, 0xFF], "PUSH -1"),
        (&[0x41, 0x90], "XCHG R8D, EAX"),
        (&[0x0F, 0x05], "SYSCALL"),
        (&[0x31, 0xC0, 0x90], "XOR EAX, EAX; NOP"),
    ] {
        assert_eq!(dis(bytes), text, "{bytes:02X?}");
    }
    assert_eq!(disassemble_line(&[0x75, 0xF9], 0x0C), "JNZ 0x0007");
    assert_eq!(disassemble_line(&[0xE8, 1, 0, 0, 0], 0), "CALL 0x0006");
}

#[test]
fn unknown_and_partial_bytes_become_data() {
    assert_eq!(dis(&[]), "");
    assert_eq!(dis(&[0x06]), "db 0x06");
    assert_eq!(dis(&[0x06, 0x90]), "db 0x06; NOP");
    assert_eq!(dis(&[0xB8, 0x01, 0x00]), "db 0xB8, 0x01, 0x00");
    assert_eq!(dis(&[0x66; 40]).matches("0x66").count(), 40);
    // Every one and two byte prefix of the whole opcode space must not panic.
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            let _ = dis(&[a, b]);
            let _ = dis(&[a, b, 0xFF, 0x25, 0x80, 0, 0, 0, 0, 0, 0, 0]);
            let _ = dis(&[0x48, a, b, 0x04, 0x25, 0, 0, 0, 0, 0, 0, 0]);
        }
    }
}

#[test]
fn every_supported_form_executes_without_panicking() {
    let mut cpu = CpuEmulator::new();
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            for prefix in [&[][..], &[0x48], &[0x66], &[0x0F]] {
                let mut code = prefix.to_vec();
                code.extend([a, b, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                if decode(&code, 0).is_ok() {
                    cpu.load_program(&code).unwrap();
                    cpu.step();
                }
            }
        }
    }
}

#[test]
fn partial_register_writes() {
    let mut cpu = CpuEmulator::new();
    let regs = &mut cpu.regs;
    let full = 0x1122_3344_5566_7788;
    regs.write(RegId::Rax, Width::Qword, false, full);
    regs.write(RegId::Rax, Width::Byte, false, 0xAA);
    assert_eq!(regs.get(RegId::Rax), 0x1122_3344_5566_77AA);
    regs.write(RegId::Rax, Width::Byte, true, 0xBB);
    assert_eq!(regs.get(RegId::Rax), 0x1122_3344_5566_BBAA);
    regs.write(RegId::Rax, Width::Word, false, 0xCCDD);
    assert_eq!(regs.get(RegId::Rax), 0x1122_3344_5566_CCDD);
    regs.write(RegId::Rax, Width::Dword, false, 0xEEEE_FFFF);
    assert_eq!(regs.get(RegId::Rax), 0xEEEE_FFFF);

    // mov rax, -1 ; mov eax, 5
    let (cpu, ..) = run(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF, 0xB8, 5, 0, 0, 0, 0xF4]);
    assert_eq!(cpu.regs.get(RegId::Rax), 5);
}

/// Runs `mov eax, a ; <op> eax, imm32` and returns (ZF, CF, SF, OF).
fn flags_after(a: u32, opcode: u8, b: u32) -> (bool, bool, bool, bool) {
    let mut code = vec![0xB8];
    code.extend(a.to_le_bytes());
    code.push(opcode);
    code.extend(b.to_le_bytes());
    let (cpu, ..) = run(&code);
    let f = cpu.regs.flags;
    (f.zf, f.cf, f.sf, f.of)
}

#[test]
fn arithmetic_flags() {
    const ADD: u8 = 0x05;
    const SUB: u8 = 0x2D;
    const CMP: u8 = 0x3D;
    assert_eq!(flags_after(u32::MAX, ADD, 1), (true, true, false, false));
    assert_eq!(flags_after(0x7FFF_FFFF, ADD, 1), (false, false, true, true));
    assert_eq!(flags_after(0x8000_0000, ADD, 0x8000_0000), (true, true, false, true));
    assert_eq!(flags_after(0, SUB, 1), (false, true, true, false));
    assert_eq!(flags_after(0x8000_0000, SUB, 1), (false, false, false, true));
    assert_eq!(flags_after(7, CMP, 7), (true, false, false, false));
    assert_eq!(flags_after(1, CMP, 2), (false, true, true, false));
}

#[test]
fn loop_sums_one_to_five() {
    let code = [
        0x31, 0xC0, // xor eax, eax
        0xB9, 5, 0, 0, 0, // mov ecx, 5
        0x01, 0xC8, // add eax, ecx
        0xFF, 0xC9, // dec ecx
        0x75, 0xFA, // jnz -6
        0xF4,
    ];
    let (cpu, _, stop) = run(&code);
    assert_eq!(stop, StepOutcome::Halted);
    assert_eq!(cpu.regs.get(RegId::Rax), 15);
    assert_eq!(cpu.instruction_count, 2 + 5 * 3 + 1);
}

#[test]
fn sys_write_reads_virtual_ram() {
    let mut code = vec![
        0xB8, 1, 0, 0, 0, // mov eax, 1
        0xBF, 1, 0, 0, 0, // mov edi, 1
        0x48, 0x8D, 0x35, 8, 0, 0, 0, // lea rsi, [rip+8]
        0xBA, 3, 0, 0, 0, // mov edx, 3
        0x0F, 0x05, // syscall
        0xF4,
    ];
    code.extend(b"ok\n");
    let (cpu, out, _) = run(&code);
    assert_eq!(out, b"ok\n");
    assert_eq!(cpu.regs.get(RegId::Rax), 3);
}

#[test]
fn stack_call_ret_and_exit() {
    // call +6 ; mov edi, eax ... a subroutine doubles 21 and returns.
    let code = [
        0xE8, 0x09, 0, 0, 0, // call 0x0E
        0x89, 0xC7, // mov edi, eax
        0xB8, 60, 0, 0, 0, // mov eax, 60
        0x0F, 0x05, // syscall
        0x6A, 21, // push 21
        0x58, // pop rax
        0x01, 0xC0, // add eax, eax
        0xC3, // ret
    ];
    let (cpu, ..) = run(&code);
    assert_eq!(cpu.regs.get(RegId::Rdi), 42);
    assert_eq!(cpu.regs.get(RegId::Rsp), STACK_TOP);
    assert!(cpu.is_finished());
}

#[test]
fn multiply_divide_and_shifts() {
    // mov eax, -7 ; cdq ; mov ecx, 2 ; idiv ecx
    let (cpu, ..) = run(&[0xB8, 0xF9, 0xFF, 0xFF, 0xFF, 0x99, 0xB9, 2, 0, 0, 0, 0xF7, 0xF9]);
    assert_eq!(cpu.regs.get(RegId::Rax), 0xFFFF_FFFD);
    assert_eq!(cpu.regs.get(RegId::Rdx), 0xFFFF_FFFF);
    // mov al, 200 ; mov cl, 3 ; mul cl ; shr ax, 4
    let (cpu, ..) = run(&[0xB0, 200, 0xB1, 3, 0xF6, 0xE1, 0x66, 0xC1, 0xE8, 4]);
    assert_eq!(cpu.regs.get(RegId::Rax), 600 >> 4);
}

#[test]
fn faults_leave_rip_on_the_instruction() {
    // xor ecx, ecx ; div ecx
    let (cpu, _, stop) = run(&[0x31, 0xC9, 0xF7, 0xF1]);
    assert_eq!(stop, StepOutcome::Fault(CpuFault::DivideByZero { rip: 2 }));
    assert_eq!(cpu.regs.rip, 2);
    // mov eax, [0x10000]
    let (_, _, stop) = run(&[0x8B, 0x04, 0x25, 0, 0, 1, 0]);
    assert!(matches!(stop, StepOutcome::Fault(CpuFault::MemoryOutOfBounds { .. })));
    let (_, _, stop) = run(&[0x06]);
    assert!(matches!(stop, StepOutcome::Fault(CpuFault::InvalidOpcode { .. })));
}

#[test]
fn breakpoints_stop_once_then_pass() {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(&[0x90, 0x90]).unwrap();
    cpu.breakpoints.insert(1);
    assert_eq!(cpu.step(), StepOutcome::Executed);
    assert_eq!(cpu.step(), StepOutcome::BreakpointHit);
    assert_eq!(cpu.regs.rip, 1);
    assert_eq!(cpu.step(), StepOutcome::Executed);
    assert_eq!(cpu.step(), StepOutcome::Halted);
}

#[test]
fn step_back_restores_registers_flags_and_memory() {
    let mut cpu = CpuEmulator::new();
    // mov eax, 0x1234 ; push rax ; sub eax, eax
    cpu.load_program(&[0xB8, 0x34, 0x12, 0, 0, 0x50, 0x29, 0xC0]).unwrap();
    cpu.step();
    cpu.step();
    assert_eq!(cpu.last_modified_addr, Some(0xFFE8..0xFFF0));
    cpu.step();
    assert!(cpu.regs.flags.zf);
    assert_eq!(cpu.last_modified_addr, None);

    assert!(cpu.step_back());
    assert!(!cpu.regs.flags.zf);
    assert_eq!((cpu.regs.rip, cpu.regs.get(RegId::Rax)), (6, 0x1234));
    assert_eq!(cpu.last_modified_addr, Some(0xFFE8..0xFFF0));
    assert!(cpu.step_back());
    assert_eq!(cpu.regs.get(RegId::Rsp), STACK_TOP);
    assert_eq!(cpu.memory.read(0xFFE8, Width::Qword), Ok(0));
    assert_eq!(cpu.instruction_count, 1);
    assert!(cpu.step_back());
    assert!(!cpu.step_back());
    assert_eq!((cpu.regs.rip, cpu.instruction_count), (0, 0));
}

#[test]
fn step_back_leaves_a_halt_or_fault() {
    let (mut cpu, _, _) = run(&[0x31, 0xC9, 0xF7, 0xF1]); // div by zero
    assert!(cpu.is_finished());
    assert!(cpu.step_back());
    assert!(!cpu.is_finished());
    let (mut cpu, ..) = run(&[0xF4]);
    assert!(cpu.step_back());
    assert!(!cpu.is_finished());
}

#[test]
fn history_is_a_bounded_ring() {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(&[0xFF, 0xC0, 0xEB, 0xFC]).unwrap(); // inc eax ; jmp 0
    for _ in 0..2000 {
        cpu.step();
    }
    assert_eq!(cpu.history.len(), HISTORY_CAPACITY);
    while cpu.step_back() {}
    assert_eq!(cpu.instruction_count, 2000 - HISTORY_CAPACITY as u64);
    assert_eq!(cpu.regs.get(RegId::Rax), (2000 - HISTORY_CAPACITY as u64) / 2);
}

#[test]
fn stack_view_follows_rsp() {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(&[0x6A, 0x11, 0x6A, 0x22]).unwrap(); // push 0x11 ; push 0x22
    cpu.step();
    cpu.step();
    let slots = stack_slots(&cpu.memory, cpu.regs.get(RegId::Rsp));
    let top = slots.iter().find(|slot| slot.offset == 0).unwrap();
    assert_eq!((top.address, top.value), (0xFFE0, 0x22));
    let next = slots.iter().find(|slot| slot.offset == 8).unwrap();
    assert_eq!(next.value, 0x11);
    assert_eq!(slots[0].address, STACK_TOP);
    // Hostile stack pointers must not panic.
    for rsp in [0, 3, 0x8000, 0xFFF9, 0x10000, u64::MAX] {
        assert!(stack_slots(&cpu.memory, rsp).len() <= 64);
    }
}
