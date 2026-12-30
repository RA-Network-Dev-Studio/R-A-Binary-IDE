use super::terminal::AnsiParser;
use super::{AnsiColor, AnsiStyle, StdinBuffer, StyledSegment, Terminal};
use crate::cpu::{CpuEmulator, RegId, StepOutcome, SyscallEvent};
use crate::state::{ExecutionStatus, IdeState, Template, MAX_SPEED_BATCH};

fn segment(text: &str, color: Option<AnsiColor>, bold: bool) -> StyledSegment {
    StyledSegment {
        text: text.to_string(),
        style: AnsiStyle {
            color,
            bright: false,
            bold,
        },
    }
}

fn expected() -> Vec<StyledSegment> {
    vec![
        segment("OK", Some(AnsiColor::Green), false),
        segment(" ", None, false),
        segment("INFO", Some(AnsiColor::Cyan), true),
    ]
}

const COLORED: &[u8] = b"\x1b[32mOK\x1b[0m \x1b[1;36mINFO\x1b[0m";

#[test]
fn parses_sgr_into_styled_segments() {
    let mut segments = Vec::new();
    AnsiParser::default().feed(COLORED, &mut segments);
    assert_eq!(segments, expected());
}

#[test]
fn escape_sequences_may_be_split_at_any_byte() {
    for split in 0..=COLORED.len() {
        let mut terminal = Terminal::default();
        terminal.write(0, &COLORED[..split]);
        terminal.write(split as u64, &COLORED[split..]);
        assert_eq!(terminal.lines()[0].segments, expected(), "split at {split}");
    }
}

#[test]
fn bright_colors_and_extended_colors() {
    let mut segments = Vec::new();
    AnsiParser::default().feed(b"\x1b[38;5;31;91mX\x1b[2J\x1b[mY", &mut segments);
    assert_eq!(segments[0].style.color, Some(AnsiColor::Red));
    assert!(segments[0].style.bright);
    assert_eq!(segments[1], segment("Y", None, false));
}

#[test]
fn rewinding_restores_the_color_state() {
    let mut terminal = Terminal::default();
    terminal.write(0, b"\x1b[31mab\n");
    terminal.write(8, b"\x1b[0mc");
    terminal.rewind(8);
    terminal.write(8, b"d");
    assert_eq!(terminal.text(), ["ab", "d"]);
    assert_eq!(
        terminal.lines()[1].segments[0].style.color,
        Some(AnsiColor::Red)
    );
}

#[test]
fn stdin_buffer_edits_a_line() {
    let mut input = StdinBuffer::default();
    for c in "Royy".chars() {
        input.push(c);
    }
    input.backspace();
    assert_eq!(input.take_line(), b"Roy\n");
    assert_eq!(input.text(), "");
}

/// xor eax, eax ; xor edi, edi ; mov esi, 0x2000 ; mov edx, 32 ; syscall ; hlt
const READ_PROGRAM: &[u8] = &[
    0x31, 0xC0, 0x31, 0xFF, 0xBE, 0x00, 0x20, 0x00, 0x00, 0xBA, 0x20, 0x00, 0x00, 0x00, 0x0F, 0x05,
    0xF4,
];

#[test]
fn sys_read_suspends_and_resumes() {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(READ_PROGRAM).unwrap();
    for _ in 0..4 {
        assert_eq!(cpu.step(), StepOutcome::Executed);
    }
    let waiting = StepOutcome::WaitingForStdin {
        buf_addr: 0x2000,
        max_len: 32,
    };
    assert_eq!(cpu.step(), waiting);
    // Waiting changes nothing, however often it is asked.
    assert_eq!(cpu.step(), waiting);
    assert_eq!((cpu.regs.rip, cpu.instruction_count), (14, 4));

    cpu.push_input(b"Roy\n");
    assert!(matches!(
        cpu.step(),
        StepOutcome::Syscall(SyscallEvent::Read { .. })
    ));
    assert_eq!(cpu.memory.slice(0x2000, 4).unwrap(), b"Roy\n");
    assert_eq!(cpu.regs.get(RegId::Rax), 4);
    assert_eq!(cpu.step(), StepOutcome::Halted);

    // Step Back undoes the read and gives the input back.
    assert!(cpu.step_back());
    assert!(cpu.step_back());
    assert_eq!(cpu.memory.slice(0x2000, 4).unwrap(), [0; 4]);
    assert_eq!(cpu.output_len, 0);
    assert!(matches!(
        cpu.step(),
        StepOutcome::Syscall(SyscallEvent::Read { .. })
    ));
}

#[test]
fn keyboard_interrupts_wait_then_return_keys() {
    // mov ah, 0 ; int 0x16 ; mov ah, 1 ; int 0x21 ; hlt
    let mut cpu = CpuEmulator::new();
    cpu.load_program(&[0xB4, 0x00, 0xCD, 0x16, 0xB4, 0x01, 0xCD, 0x21, 0xF4])
        .unwrap();
    cpu.step();
    assert!(matches!(cpu.step(), StepOutcome::WaitingForStdin { .. }));
    cpu.push_input(b"a\n");
    cpu.step();
    assert_eq!(cpu.regs.get(RegId::Rax), u64::from(b'a'));
    cpu.step();
    cpu.step();
    // Enter reads as a carriage return.
    assert_eq!(cpu.regs.get(RegId::Rax) & 0xFF, 0x0D);
}

fn run_until_it_stops(state: &mut IdeState) {
    for _ in 0..1000 {
        if !state.tick(MAX_SPEED_BATCH) {
            return;
        }
    }
    panic!("still running");
}

#[test]
fn interactive_echo_template_greets_the_user() {
    let mut state = IdeState::new();
    state.load_template(Template::InteractiveEcho);
    state.run();
    run_until_it_stops(&mut state);
    assert_eq!(state.status, ExecutionStatus::WaitingForInput);
    for c in "World".chars() {
        state.type_char(c);
    }
    let generation = state.run_generation;
    state.submit_input();
    assert_eq!(state.status, ExecutionStatus::Running);
    assert_ne!(state.run_generation, generation);
    run_until_it_stops(&mut state);
    assert_eq!(state.status, ExecutionStatus::Halted);
    assert_eq!(
        state.terminal.program_text(),
        "Type your name: World\nHello, World\n"
    );
}

#[test]
fn stepping_into_a_read_stays_paused_and_ctrl_c_aborts() {
    let mut state = IdeState::new();
    state.load_template(Template::InteractiveEcho);
    // Nine instructions lead up to the read.
    for _ in 0..10 {
        state.step();
    }
    assert_eq!(state.status, ExecutionStatus::WaitingForInput);
    state.type_char('x');
    state.submit_input();
    assert_eq!(state.status, ExecutionStatus::Paused);

    state.reset();
    state.run();
    run_until_it_stops(&mut state);
    state.abort();
    assert_eq!(state.status, ExecutionStatus::Halted);
    assert!(!state.tick(MAX_SPEED_BATCH));
}
