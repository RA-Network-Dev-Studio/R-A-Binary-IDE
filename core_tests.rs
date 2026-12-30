//! Fast test harness for everything that does not depend on GPUI:
//! `cargo test --test core_tests`
#![allow(dead_code, unused_imports)]

#[path = "src/console/mod.rs"]
mod console;
#[path = "src/auth/mod.rs"]
mod auth;
#[path = "src/cpu/mod.rs"]
mod cpu;
#[path = "src/editor/mod.rs"]
mod editor;
#[path = "src/export/mod.rs"]
mod export;
#[path = "src/gpu/mod.rs"]
mod gpu;
#[path = "src/i18n.rs"]
mod i18n;
#[path = "src/palette.rs"]
mod palette;
#[path = "src/project/mod.rs"]
mod project;
#[path = "src/state.rs"]
mod state;
#[path = "src/translator/mod.rs"]
mod translator;
#[path = "src/release/mod.rs"]
mod release;
#[path = "src/security.rs"]
mod security;

/// Snippets, the PE32+ builder and source files.
#[cfg(test)]
mod snippets_and_exports {
    use std::path::PathBuf;

    use crate::cpu::disassemble_line;
    use crate::cpu::RegId;
    use crate::editor::{snippets, BinaryDocument, BinaryLine, LineStatus};
    use crate::export::{self, pe64};
    use crate::state::{ExecutionStatus, IdeState, Template, MAX_SPEED_BATCH};

    /// A directory removed when the test ends, pass or fail.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("binary-ide-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn u16_at(image: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(image[at..at + 2].try_into().unwrap())
    }

    fn u32_at(image: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(image[at..at + 4].try_into().unwrap())
    }

    fn u64_at(image: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(image[at..at + 8].try_into().unwrap())
    }

    fn c_string(image: &[u8], at: usize) -> &str {
        let end = at + image[at..].iter().position(|&b| b == 0).unwrap();
        std::str::from_utf8(&image[at..end]).unwrap()
    }

    /// Checks headers, sections, imports and payload of an image built for `code`.
    fn check_image(code: &[u8]) {
        let image = pe64::build_windows_pe64_exe(code).unwrap();
        assert_eq!(&image[..2], b"MZ");
        let pe = u32_at(&image, 0x3C) as usize;
        assert_eq!(&image[pe..pe + 4], b"PE\0\0");
        assert_eq!(u16_at(&image, pe + 4), 0x8664);
        assert_eq!(u16_at(&image, pe + 6), 3, "sections");
        assert_eq!(u16_at(&image, pe + 22), 0x0022);
        let optional = pe + 24;
        assert_eq!(u16_at(&image, optional), 0x020B);
        assert_eq!(u32_at(&image, optional + 16), 0x1000, "entry point");
        assert_eq!(u64_at(&image, optional + 24), 0x1_4000_0000);
        assert_eq!(u32_at(&image, optional + 32), 0x1000);
        assert_eq!(u32_at(&image, optional + 36), 0x200);
        assert_eq!(u16_at(&image, optional + 68), 3, "console subsystem");

        // (virtual size, RVA, raw size, raw offset) of each section.
        let table = optional + u16_at(&image, pe + 20) as usize;
        let sections: Vec<[u32; 4]> = (0..3)
            .map(|i| std::array::from_fn(|f| u32_at(&image, table + i * 40 + 8 + f * 4)))
            .collect();
        for &[virtual_size, rva, raw_size, raw] in &sections {
            assert_eq!(rva % 0x1000, 0);
            assert_eq!(raw % 0x200, 0);
            assert_eq!(raw_size % 0x200, 0);
            assert!(virtual_size > 0);
            assert!((raw + raw_size) as usize <= image.len());
        }
        let [text_size, text_rva, _, text_raw] = sections[0];
        let [idata_size, idata_rva, idata_raw_size, idata_raw] = sections[1];
        assert!(text_rva + text_size <= idata_rva, "sections overlap");
        let [data_size, data_rva, data_raw_size, data_raw] = sections[2];
        assert!(idata_rva + idata_size <= data_rva);
        assert_eq!(data_size, pe64::VM_RAM_SIZE);
        assert_eq!(data_raw + data_raw_size, image.len() as u32);
        assert_eq!(data_raw, idata_raw + idata_raw_size);
        assert_eq!(u32_at(&image, optional + 56), data_rva + data_size);
        assert_eq!(&image[data_raw as usize..data_raw as usize + code.len()], code);

        let payload = text_raw as usize + pe64::USER_CODE_OFFSET;
        assert_eq!(&image[payload..payload + code.len()], code);
        assert_eq!(image[payload + code.len()], 0xC3);

        // Follow the import directory the way the loader does.
        let offset = |rva: u32| (rva - idata_rva + idata_raw) as usize;
        let descriptor = offset(u32_at(&image, optional + 112 + 8));
        let lookup = offset(u32_at(&image, descriptor));
        let address_rva = u32_at(&image, descriptor + 16);
        assert_eq!(
            c_string(&image, offset(u32_at(&image, descriptor + 12))),
            "KERNEL32.dll"
        );
        let names: Vec<&str> = (0..)
            .map(|i| u64_at(&image, lookup + i * 8))
            .take_while(|&entry| entry != 0)
            .map(|entry| c_string(&image, offset(entry as u32) + 2))
            .collect();
        assert_eq!(names, ["ExitProcess", "GetStdHandle", "WriteConsoleA", "ReadConsoleA", "WriteFile", "ReadFile", "GetLastError"]);
        assert_eq!(
            image[lookup..lookup + 64],
            image[offset(address_rva)..offset(address_rva) + 64]
        );

        // Every `call [rip+x]` in the trampoline lands on an import slot.
        let stub = &image[text_raw as usize..payload];
        let mut slots = Vec::new();
        for at in 0..stub.len() - 6 {
            if stub[at..at + 2] == [0xFF, 0x15] {
                let target = text_rva + at as u32 + 6 + u32_at(stub, at + 2);
                slots.push(target - address_rva);
            }
        }
        assert_eq!(slots, [8, 16, 0]);
    }

    #[test]
    fn pe32_plus_image_is_well_formed() {
        // mov eax, 42 ; ret
        check_image(&[0xB8, 0x2A, 0, 0, 0, 0xC3]);
        check_image(&Template::CounterLoop.document().complete_program());
        // Code that pushes .text across section boundaries moves .idata.
        for size in [0xEFF, 0xF00, 0x2000, 0x8000] {
            check_image(&vec![0x90; size]);
        }
    }

    fn run_to_stop(state: &mut IdeState) {
        state.run();
        while state.tick(MAX_SPEED_BATCH) {}
    }

    #[test]
    fn every_snippet_compiles_and_disassembles() {
        let library = snippets::library();
        assert_eq!(library.len(), 6);
        for snippet in &library {
            let mut document = BinaryDocument::default();
            snippet.insert_into(&mut document).unwrap();
            assert_eq!(document.lines().len(), snippet.bit_lines.len());
            let bytes = document.to_machine_bytes().unwrap();
            assert_eq!(bytes.len(), snippet.byte_len(), "{}", snippet.name);
            for (index, line) in document.parsed_lines().iter().enumerate() {
                assert_eq!(line.status, LineStatus::Complete);
                let text = disassemble_line(&line.bytes, line.offset_bytes as u64);
                // Print String ends in its message, which is data.
                let data = snippet.name.starts_with("Print") && index == 6;
                assert!(data || !text.starts_with("db "), "{}: {text}", snippet.name);
            }
        }
    }

    #[test]
    fn stacked_snippets_run_in_the_vm() {
        let mut state = IdeState::new();
        for index in 0..6 {
            state.insert_snippet(index);
        }
        run_to_stop(&mut state);
        assert_eq!(state.status, ExecutionStatus::WaitingForInput);
        state.paste_input("ok\n");
        while state.tick(MAX_SPEED_BATCH) {}
        assert_eq!(state.status, ExecutionStatus::Halted);
        assert!(state.active_lines().iter().any(|line| line == "HI"));
        assert!(state
            .active_lines()
            .iter()
            .any(|line| line == "program exited with code 0"));
        assert_eq!(state.cpu.memory.slice(0x2000, 3).unwrap(), b"ok\n");
        // Red pixel at (32, 32) of the 64x64 screen.
        let pixel = 0x8000 + (32 * 64 + 32) * 4;
        assert_eq!(state.cpu.memory.slice(pixel, 4).unwrap(), [255, 0, 0, 255]);
        assert_eq!(state.cpu.regs.get(RegId::Rsp), 0xFFF0);
    }

    #[test]
    fn insertion_keeps_breakpoints_and_the_marker_on_their_lines() {
        let mut state = IdeState::new();
        state.load_template(Template::CounterLoop);
        state.document.toggle_breakpoint(2);
        state.step();
        assert_eq!(state.document.active_exec_line, Some(1));
        // The cursor is on line 0, so the loop goes in after it.
        state.insert_snippet(2);
        assert_eq!(state.document.active_exec_line, Some(4));
        assert!(state.document.has_breakpoint(5) && !state.document.has_breakpoint(2));
        assert_eq!(state.cpu.regs.rip, 12);
        assert_eq!(state.document.cursor_line(), 3);
        assert!(state
            .active_lines()
            .iter()
            .any(|line| line.contains("10 bytes on lines 2-4")));
    }

    #[test]
    fn workspace_round_trip_keeps_lines_and_breakpoints() {
        let dir = TempDir::new("round-trip");
        let path = dir.0.join("workspace.bs64");
        let mut document = BinaryDocument::from_lines(vec![
            BinaryLine::from_bytes(&[0x48, 0x89, 0xE5], "mov rbp, rsp ; frame"),
            BinaryLine::default(),
            BinaryLine::from_bits("101", "half typed").unwrap(),
            BinaryLine::from_bits("", "note only").unwrap(),
            BinaryLine::from_bytes(&[0xF4], ""),
            BinaryLine::default(),
        ]);
        for line in [0, 1, 4] {
            document.toggle_breakpoint(line);
        }
        export::save_binary_source(&path, &document).unwrap();
        let loaded = export::load_binary_source(&path).unwrap();
        assert_eq!(loaded.lines(), document.lines());
        for line in 0..document.lines().len() {
            assert_eq!(loaded.has_breakpoint(line), document.has_breakpoint(line));
        }
        // CRLF endings and a byte order mark load the same way.
        let text = export::format_binary_source(&document).replace('\n', "\r\n");
        let windows = export::parse_binary_source(&format!("\u{feff}{text}")).unwrap();
        assert_eq!(windows.lines(), document.lines());
        assert!(export::parse_binary_source("0101\n012\n")
            .unwrap_err()
            .to_string()
            .contains("line 2"));
    }

    #[test]
    fn save_load_and_export_through_the_ide() {
        let dir = TempDir::new("ide-files");
        let mut state = IdeState::new();
        state.export_dir = dir.0.clone();

        // Nothing to export, then an unfinished byte: no files either way.
        state.export_bin();
        state.edit(|doc| doc.insert_char('1'));
        state.build_exe();
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);

        state.load_template(Template::CounterLoop);
        let code = state.document.complete_program();
        state.export_bin();
        assert_eq!(std::fs::read(dir.0.join("program.bin")).unwrap(), code);
        state.build_exe();
        assert_eq!(
            std::fs::read(dir.0.join("program.exe")).unwrap(),
            pe64::build_windows_pe64_exe(&code).unwrap()
        );
        assert!(state
            .active_lines()
            .iter()
            .any(|line| line.starts_with("warning: line 6: HLT")));

        state.document.toggle_breakpoint(2);
        state.save_workspace();
        state.load_template(Template::HelloConsole);
        let replaced = state.document.complete_program();
        state.load_workspace();
        assert_eq!(state.document.complete_program(), code);
        assert!(state.document.has_breakpoint(2));
        assert_eq!(state.status, ExecutionStatus::Idle);
        let backup = export::load_binary_source(&dir.0.join("autosave.bs64")).unwrap();
        assert_eq!(backup.complete_program(), replaced);
    }

    #[test]
    fn a_failed_load_leaves_the_buffer_alone() {
        let dir = TempDir::new("bad-load");
        let mut state = IdeState::new();
        state.export_dir = dir.0.clone();
        state.edit(|doc| doc.paste("10010000"));
        state.load_workspace();
        std::fs::write(dir.0.join("workspace.bs64"), "not bits\n").unwrap();
        state.load_workspace();
        assert_eq!(state.document.complete_program(), [0x90]);
    }

    #[test]
    fn windows_warnings_cover_vm_only_features() {
        let found = |template: Template| export::windows_incompatibilities(&template.document());
        assert!(found(Template::HelloConsole).is_empty());
        assert!(found(Template::InteractiveEcho).is_empty());
        assert!(found(Template::PixelGradient)[0].0.starts_with("INT"));
        let portable = BinaryDocument::from_lines(vec![BinaryLine::from_bytes(
            &[0xB8, 0x2A, 0, 0, 0, 0xC3],
            "",
        )]);
        assert!(export::windows_incompatibilities(&portable).is_empty());
    }
}

#[cfg(test)]
mod native_windows_exports {
    use crate::cpu::disassembler::{decode, Mnemonic, Operand};
    use crate::editor::templates;
    use crate::export::pe64::{self, translate_syscalls_for_windows};

    const USER: u32 = 0x1100;
    const DISPATCHER: u32 = 0x9000;
    const DATA: u32 = 0xa000;

    fn translate(bytes: &[u8]) -> pe64::WindowsTranslation {
        translate_syscalls_for_windows(bytes, USER, DISPATCHER, DATA).unwrap()
    }

    fn direct_target(bytes: &[u8], at: usize) -> u64 {
        let inst = decode(&bytes[at..], USER as u64 + at as u64).unwrap();
        let Operand::Rel(displacement) = inst.operands[0] else { panic!("expected relative target") };
        inst.address.wrapping_add(inst.len as u64).wrapping_add_signed(displacement)
    }

    #[test]
    fn template_syscalls_and_rip_references_relocate() {
        for (document, expected) in [(templates::hello_console(), 2), (templates::interactive_echo(), 5)] {
            let original = document.complete_program();
            let translated = translate(&original);
            assert_eq!(translated.syscalls.len(), expected);
            for &(old, new) in &translated.syscalls {
                assert_eq!(&original[old..old + 2], &[0x0F, 0x05]);
                assert_eq!(translated.bytes[new], 0xE8);
                assert_eq!(direct_target(&translated.bytes, new), DISPATCHER as u64);
            }
            for line in document.parsed_lines() {
                let Ok(inst) = decode(&line.bytes, line.offset_bytes as u64) else { continue; };
                if inst.mnemonic != Mnemonic::Lea { continue; }
                let Operand::Mem(old_mem) = inst.operands[1] else { continue; };
                if !old_mem.rip_relative { continue; }
                let old_target = (inst.address as i64 + inst.len as i64 + old_mem.disp) as usize;
                let new_at = translated.offsets[line.offset_bytes];
                let new_inst = decode(&translated.bytes[new_at..], USER as u64 + new_at as u64).unwrap();
                let Operand::Mem(new_mem) = new_inst.operands[1] else { panic!("expected RIP operand") };
                let target = new_inst.address.wrapping_add(new_inst.len as u64).wrapping_add_signed(new_mem.disp);
                assert_eq!(target, USER as u64 + translated.offsets[old_target] as u64);
                assert_eq!(translated.bytes[translated.offsets[old_target]], original[old_target]);
            }
            let image = pe64::build_windows_pe64_exe(&original).unwrap();
            assert!(image.windows(b"ReadConsoleA\0".len()).any(|window| window == b"ReadConsoleA\0"));
        }
    }

    #[test]
    fn immediate_and_unreachable_data_with_syscall_bytes_are_untouched() {
        let immediate = [0xb8, 0x0f, 0x05, 0, 0, 0xf4, 0x0f, 0x05];
        let output = translate(&immediate);
        assert!(output.syscalls.is_empty());
        assert_eq!(output.bytes, immediate);
        let jump = [0xeb, 0x02, 0x0f, 0x05, 0xb8, 60, 0, 0, 0, 0x0f, 0x05, 0x0f, 0x05];
        let output = translate(&jump);
        assert_eq!(output.syscalls.len(), 1);
        assert_eq!(direct_target(&output.bytes, 0), USER as u64 + output.offsets[4] as u64);
        assert_eq!(&output.bytes[output.offsets[2]..output.offsets[4]], &[0x0f, 0x05]);
        assert_eq!(&output.bytes[output.offsets[11]..], &[0x0f, 0x05]);
    }

    #[test]
    fn branches_crossing_syscalls_widen_and_preserve_targets() {
        for opcode in [0x74, 0xe2] {
            let mut original = vec![opcode, 127];
            for _ in 0..18 { original.extend_from_slice(&[0xb8, 1, 0, 0, 0, 0x0f, 0x05]); }
            original.resize(129, 0x90);
            original.push(0xc3);
            let output = translate(&original);
            assert_eq!(output.syscalls.len(), 18);
            let branch_at = if opcode == 0xe2 { 4 } else { 0 };
            assert_eq!(direct_target(&output.bytes, branch_at), USER as u64 + output.offsets[129] as u64);
        }
        let backward = [0xb8, 1, 0, 0, 0, 0x0f, 0x05, 0xeb, 0xf7];
        let output = translate(&backward);
        assert_eq!(direct_target(&output.bytes, output.offsets[7]), USER as u64);
    }

    #[test]
    fn constant_computed_exit_does_not_disassemble_inline_data() {
        let code = [0x31, 0xc0, 0x83, 0xc0, 60, 0x0f, 0x05, 0x0f, 0x05];
        let translated = translate(&code);
        assert_eq!(translated.syscalls.len(), 1);
        assert_eq!(&translated.bytes[translated.offsets[7]..], &[0x0f, 0x05]);
    }

    #[cfg(windows)]
    fn run_native(image: &[u8], input: &[u8], name: &str) -> std::process::Output {
        use std::{io::Write, process::{Command, Stdio}, time::{Duration, Instant}};
        let dir = std::env::temp_dir().join(format!("ra-native-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("program.exe");
        std::fs::write(&exe, image).unwrap();
        let mut child = Command::new(&exe).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline { child.kill().unwrap(); child.wait().unwrap(); panic!("native program timed out: {name}"); }
            std::thread::sleep(Duration::from_millis(20));
        }
        let result = child.wait_with_output().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        result
    }

    #[cfg(windows)]
    #[test]
    fn native_dispatcher_preserves_flags_and_volatile_registers_across_loop() {
        let mut code = vec![
            0x41, 0xBA, 0x34, 0x12, 0, 0, // mov r10d,0x1234
            0xB9, 2, 0, 0, 0, // mov ecx,2
        ];
        let loop_start = code.len();
        code.extend_from_slice(&[
            0x41, 0x81, 0xFA, 0x34, 0x12, 0, 0, // cmp r10d,0x1234
            0xB8, 1, 0, 0, 0, // mov eax,1
            0xBF, 1, 0, 0, 0, // mov edi,1
        ]);
        let lea = code.len();
        code.extend_from_slice(&[0x48, 0x8D, 0x35, 0, 0, 0, 0]);
        code.extend_from_slice(&[0xBA, 1, 0, 0, 0, 0x0F, 0x05]);
        let flags_branch = code.len();
        code.extend_from_slice(&[0x75, 0]); // JNZ if dispatcher lost ZF
        code.extend_from_slice(&[0x83, 0xF8, 1]); // cmp eax,1
        let result_branch = code.len();
        code.extend_from_slice(&[0x75, 0]);
        let loop_at = code.len();
        code.extend_from_slice(&[0xE2, (loop_start as isize - (loop_at + 2) as isize) as i8 as u8]);
        code.extend_from_slice(&[0x41, 0x81, 0xFA, 0x34, 0x12, 0, 0]);
        let register_branch = code.len();
        code.extend_from_slice(&[0x75, 0]);
        code.extend_from_slice(&[0xB8, 60, 0, 0, 0, 0x31, 0xFF, 0x0F, 0x05]);
        let fail = code.len();
        code.extend_from_slice(&[0xB8, 60, 0, 0, 0, 0xBF, 9, 0, 0, 0, 0x0F, 0x05]);
        let message = code.len();
        code.push(b'X');
        code[lea + 3..lea + 7].copy_from_slice(&((message as i64 - (lea + 7) as i64) as i32).to_le_bytes());
        for branch in [flags_branch, result_branch, register_branch] {
            code[branch + 1] = (fail as isize - (branch + 2) as isize) as i8 as u8;
        }
        let image = pe64::build_windows_pe64_exe(&code).unwrap();
        let output = run_native(&image, b"", "abi-loop");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(output.stdout, b"XX");
    }

    #[cfg(windows)]
    #[test]
    fn native_windows_hello_and_echo_read_and_write() {
        let hello = pe64::build_windows_pe64_exe(&templates::hello_console().complete_program()).unwrap();
        let output = run_native(&hello, b"", "hello");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(output.stdout, b"HELLO\n");
        let echo = pe64::build_windows_pe64_exe(&templates::interactive_echo().complete_program()).unwrap();
        let output = run_native(&echo, b"Ada\n", "echo");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stdout.windows(b"Type your name: ".len()).any(|w| w == b"Type your name: "), "{output:?}");
        assert!(output.stdout.ends_with(b"Ada\n"), "{output:?}");
    }
}
