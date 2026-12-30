//! Isolated, reproducible defensive adversarial tests. No attack payload is
//! executed on the host; Windows system paths and network inputs are validated
//! without deleting user files or contacting real external providers.
use ra_binary_ide::{
    auth::{self, AccountManager, AuthProvider},
    cpu::debugger::{HISTORY_BYTE_CAPACITY, HISTORY_CAPACITY},
    cpu::emulator::{MAX_STDIN_BYTES, MEMORY_SIZE},
    cpu::{CpuEmulator, CpuFault, RegId, StepOutcome, Width},
    editor::{BinaryDocument, EditorValidationError},
    export::pe64::{self, TranslationError},
    gpu::{vram, VideoMode},
    i18n::Language,
    palette::ThemeMode,
    project::{
        crypto,
        crypto_format::{
            validate_workspace_path, FormatError, ProjectWorkspace, RaBinFile, MAX_FILE_BYTES,
        },
    },
    release::sweeper::{self, SweepPlan},
    state::{IdeState, PanelTab},
    translator::ai_client::{self, AiConfig, AiProvider, AiStatus},
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ra-9c-security-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn set(cpu: &mut CpuEmulator, reg: RegId, value: u64) {
    cpu.regs.write(reg, Width::Qword, false, value);
}
fn cpu_with(code: &[u8]) -> CpuEmulator {
    let mut cpu = CpuEmulator::new();
    cpu.load_program(code).unwrap();
    cpu
}

#[test]
fn attack_cpu_oob_and_integer_overflow_memory_access() {
    let mut cpu = cpu_with(&[0x8A, 0x04, 0xC8]); // MOV AL,[RAX+RCX*8]
    for address in [u64::MAX, 0x10000, 0xFFFF] {
        assert!(cpu.memory.read(address, Width::Qword).is_err());
        assert!(cpu.memory.write(address, Width::Qword, 0x1234).is_err());
    }
    cpu.memory.write(0xFFFF, Width::Byte, 0x5A).unwrap();
    assert_eq!(cpu.memory.read(0xFFFF, Width::Byte).unwrap(), 0x5A);
    set(&mut cpu, RegId::Rax, u64::MAX);
    set(&mut cpu, RegId::Rcx, u64::MAX);
    assert!(matches!(
        cpu.step(),
        StepOutcome::Fault(CpuFault::MemoryOutOfBounds { .. })
    ));
    assert_eq!(cpu.regs.rip, 0);
    let mut cpu = cpu_with(&[0x88, 0x04, 0xC8]); // MOV [RAX+RCX*8],AL
    set(&mut cpu, RegId::Rax, u64::MAX);
    set(&mut cpu, RegId::Rcx, u64::MAX);
    let before = cpu.memory.bytes().to_vec();
    assert!(matches!(
        cpu.step(),
        StepOutcome::Fault(CpuFault::MemoryOutOfBounds { .. })
    ));
    assert_eq!(cpu.memory.bytes(), before);
}

#[test]
fn attack_cpu_div_by_zero_and_signed_min_overflow() {
    let mut zero = cpu_with(&[0x48, 0xF7, 0xF1]); // DIV RCX
    set(&mut zero, RegId::Rcx, 0);
    assert!(matches!(
        zero.step(),
        StepOutcome::Fault(CpuFault::DivideByZero { .. })
    ));
    let mut overflow = cpu_with(&[0x48, 0xF7, 0xF9]); // IDIV RCX
    set(&mut overflow, RegId::Rax, i64::MIN as u64);
    set(&mut overflow, RegId::Rdx, u64::MAX);
    set(&mut overflow, RegId::Rcx, u64::MAX);
    assert!(matches!(
        overflow.step(),
        StepOutcome::Fault(CpuFault::DivideError { .. })
    ));
    let mut shift = cpu_with(&[0x48, 0xD3, 0xE0]); // SHL RAX,CL
    set(&mut shift, RegId::Rax, 1);
    set(&mut shift, RegId::Rcx, u64::MAX);
    assert_eq!(shift.step(), StepOutcome::Executed);
    assert_eq!(shift.regs.get(RegId::Rax), 1u64 << 63);
}

#[test]
fn attack_cpu_endless_loop_history_exhaustion() {
    let mut cpu = cpu_with(&[0xB8, 0, 6, 0, 0, 0xCD, 0x10, 0xEB, 0xFC]);
    for _ in 0..2500 {
        assert_eq!(cpu.step(), StepOutcome::Executed);
    }
    assert!(cpu.history.len() <= HISTORY_CAPACITY);
    assert!(cpu.history.bytes_used() <= HISTORY_BYTE_CAPACITY);
    assert!(cpu.history.len() > 0);
    while cpu.step_back() {}
    assert_eq!(cpu.history.bytes_used(), 0);
}

#[test]
fn attack_project_zip_slip_path_traversal() {
    let mut workspace = ProjectWorkspace::new("audit");
    for path in [
        "../evil.ra-bin",
        "src/../../Windows/win.ini",
        r"C:\evil",
        "C:evil",
        "/root",
        "a/",
        "a//b",
        ".",
        "CON",
        "NUL.txt",
        "COM1",
        "LPT9.ext",
        "file:stream",
        "nul\0x",
        "a. ",
        "a/../b",
    ] {
        assert!(validate_workspace_path(path).is_err(), "{path:?}");
        assert_eq!(
            workspace.create_file(path, vec![]),
            Err(FormatError::BadPath)
        );
    }
    let deep = (0..17).map(|_| "a").collect::<Vec<_>>().join("/");
    assert!(validate_workspace_path(&deep).is_err());
    assert!(workspace.nodes.is_empty());
    workspace.create_folder("src").unwrap();
    workspace.create_file("src/main.ra-bin", vec![]).unwrap();
    assert_eq!(workspace.rename("src", "AUX"), Err(FormatError::BadPath));
    assert!(workspace.nodes.contains_key("src/main.ra-bin"));
}

fn sealed_project(plain: &[u8]) -> Vec<u8> {
    // Test fixture with deterministic salt/nonce. No production key or data.
    let salt = [3u8; 16];
    let nonce = [4u8; 12];
    let mut header = [b"RAPROJ01".as_slice(), &salt, &nonce].concat();
    let key = crypto::SecretKey(crypto::pbkdf2(b"fixture", &salt, 100_000));
    let sealed = crypto::seal(&key.0, &nonce, &header, plain);
    header.extend(sealed);
    header
}

#[test]
fn attack_project_oom_allocation_bomb() {
    let mut bin = b"RABIN01\0".to_vec();
    bin.extend_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(RaBinFile::from_bytes(&bin), Err(FormatError::Corrupt));
    let mut bin = b"RABIN01\0".to_vec();
    for text in [b"main.ra-bin".as_slice(), b"x86-64"] {
        bin.extend_from_slice(&(text.len() as u64).to_le_bytes());
        bin.extend_from_slice(text);
    }
    bin.extend_from_slice(&0u64.to_le_bytes()); // breakpoints
    bin.extend_from_slice(&u64::MAX.to_le_bytes()); // lines
    assert_eq!(RaBinFile::from_bytes(&bin), Err(FormatError::Corrupt));
    // Authenticated plaintext: empty name, active, settings and a huge node count.
    let mut plain = vec![0; 24];
    plain.extend_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        ProjectWorkspace::decrypt(&sealed_project(&plain), "fixture"),
        Err(FormatError::Corrupt)
    );
    assert_eq!(
        RaBinFile::from_bytes(&vec![0; MAX_FILE_BYTES + 1]),
        Err(FormatError::Corrupt)
    );
}

#[test]
fn attack_crypto_bit_flip_header_nonce_ciphertext_tag() {
    let mut workspace = ProjectWorkspace::new("audit");
    workspace
        .create_file("data.txt", b"private".to_vec())
        .unwrap();
    let original = workspace.encrypt("test-password").unwrap();
    for position in [0, 8, 24, 36, original.len() - 1] {
        let mut mutated = original.clone();
        mutated[position] ^= 1;
        assert!(matches!(
            ProjectWorkspace::decrypt(&mutated, "test-password"),
            Err(FormatError::Auth | FormatError::Corrupt)
        ));
    }
    let mut material = [0x5A; 32];
    crypto::zeroize(&mut material);
    assert_eq!(material, [0; 32]);
}

#[test]
fn attack_sweeper_refuses_system_and_user_root_directories() {
    let fixture = Fixture::new();
    let keep = fixture.0.join("sentinel.txt");
    std::fs::write(&keep, "preserve").unwrap();
    let mut targets = vec![
        PathBuf::from(r"C:\"),
        PathBuf::from(r"C:\Windows"),
        PathBuf::from(r"C:\Program Files"),
        std::env::temp_dir(),
    ];
    for variable in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "SystemRoot"] {
        if let Some(value) = std::env::var_os(variable) {
            targets.push(value.into());
        }
    }
    if let Some(user) = std::env::var_os("USERPROFILE") {
        targets.push(PathBuf::from(user).join("Desktop"));
    }
    for unsafe_path in targets {
        assert!(
            sweeper::is_safe_purge_target(&unsafe_path).is_err(),
            "{unsafe_path:?}"
        );
        assert!(SweepPlan::checked_targets(vec![fixture.0.clone(), unsafe_path]).is_err());
        assert_eq!(std::fs::read_to_string(&keep).unwrap(), "preserve");
    }
}

#[test]
fn attack_ai_client_url_ssrf_and_command_injection() {
    for value in [
        "file:///C:/Windows/win.ini",
        "javascript:alert(1)",
        "smb://localhost/share",
        "http://evil.com",
        "https://evil.com",
        "http://localhost:11434/api/generate & calc.exe",
        "http://localhost:11434/api/generate\nheader=x",
        "http://localhost@evil.com/api/generate",
        "http://127.1/api/generate",
        "http://localhost:11434/%0A",
        "http://localhost:11434/api/generate?x=1",
    ] {
        assert!(
            ai_client::validate_ollama_endpoint(value).is_err(),
            "{value:?}"
        );
    }
    assert!(ai_client::validate_ollama_endpoint("http://localhost:11434/api/generate").is_ok());
    let mut cfg = AiConfig::default();
    cfg.provider = AiProvider::OllamaLocal;
    cfg.ollama_endpoint = "file:///C:/Windows/win.ini".into();
    assert!(cfg.validate().is_err());
    cfg.provider = AiProvider::Groq;
    *cfg.api_key_mut().unwrap() = "fixture-key\nInjected: x".into();
    assert!(cfg.validate().is_err());
}

#[test]
fn attack_oauth_url_scheme_and_injection_guard() {
    for url in [
        "file:///C:/Windows/win.ini",
        "http://evil.com/callback",
        "http://127.0.0.1:8000/callback?x=1",
        "http://127.0.0.1:8000/callback & calc.exe",
        "http://localhost:8000/callback",
    ] {
        assert!(auth::validate_oauth_parameters("client", url).is_err());
    }
    assert!(
        auth::validate_oauth_parameters("client & calc.exe", "http://127.0.0.1:8000/callback")
            .is_err()
    );
    assert!(auth::validate_oauth_parameters("client-id", "http://127.0.0.1:8000/callback").is_ok());
    for value in [
        "https://accounts.google.com.evil.test/o/oauth2/v2/auth",
        "http://accounts.google.com/o/oauth2/v2/auth",
        "https://github.com/login/oauth/authorize?client_id=%0Aevil",
    ] {
        assert!(auth::validate_oauth_authorization_url(AuthProvider::Google, value).is_err());
    }
}

#[test]
fn attack_pe64_malformed_and_oversized_payloads() {
    for malformed in [
        &[0x48][..],
        &[0x0F][..],
        &[0x48, 0xB8, 1][..],
        &[0xE9, 0, 0][..],
    ] {
        assert!(matches!(
            pe64::build_windows_pe64_exe(malformed),
            Err(TranslationError::InvalidInstruction(_))
        ));
    }
    let oversized = vec![0; 16 * 1024 * 1024 + 1];
    assert!(matches!(
        pe64::build_windows_pe64_exe(&oversized),
        Err(TranslationError::ProgramTooLarge(_))
    ));
    let immediate = [0xB8, 0x0F, 0x05, 0, 0, 0xF4, 0x0F, 0x05];
    let translation =
        pe64::translate_syscalls_for_windows(&immediate, 0x1100, 0x4000, 0x5000).unwrap();
    assert!(translation.syscalls.is_empty());
    assert_eq!(translation.bytes, immediate);
    assert!(matches!(
        pe64::translate_syscalls_for_windows(&[0x0F, 0x05], 0, u32::MAX, 0x1000),
        Err(TranslationError::Displacement(_))
    ));
}

#[test]
fn attack_binary_editor_malicious_paste_flood() {
    let mut document = BinaryDocument::default();
    document.paste("0101").unwrap();
    for text in [
        "101\0",
        "101\u{202e}01",
        "101\x1b",
        "101\u{0085}",
        "101\u{2066}01",
    ] {
        assert!(document.paste(text).is_err());
        assert_eq!(document.lines()[0].bits(), "0101");
    }
    let flood = "1".repeat(ra_binary_ide::editor::document::MAX_PASTE_BYTES + 1);
    assert_eq!(
        document.paste(&flood),
        Err(EditorValidationError::SizeLimit)
    );
    assert_eq!(document.lines()[0].bits(), "0101");
}

#[test]
fn attack_stdin_buffer_flood_and_overflow() {
    let mut cpu = cpu_with(&[0x0F, 0x05]);
    let flood = vec![b'A'; MAX_STDIN_BYTES * 4];
    cpu.push_input(&flood);
    assert_eq!(cpu.queued_input_len(), MAX_STDIN_BYTES);
    set(&mut cpu, RegId::Rax, 0);
    set(&mut cpu, RegId::Rdi, 0);
    set(&mut cpu, RegId::Rsi, (MEMORY_SIZE - 1) as u64);
    set(&mut cpu, RegId::Rdx, 1);
    assert!(matches!(cpu.step(), StepOutcome::Syscall(_)));
    assert_eq!(
        cpu.memory
            .read((MEMORY_SIZE - 1) as u64, Width::Byte)
            .unwrap(),
        b'A' as u64
    );
    assert_eq!(cpu.queued_input_len(), MAX_STDIN_BYTES - 1);
    let mut cpu = cpu_with(&[0x0F, 0x05]);
    cpu.push_input(b"hello");
    set(&mut cpu, RegId::Rsi, 0xFFFF);
    set(&mut cpu, RegId::Rdx, u64::MAX);
    assert!(matches!(cpu.step(), StepOutcome::Syscall(_)));
    assert_eq!(cpu.regs.get(RegId::Rax), (-14i64) as u64);
    assert_eq!(cpu.queued_input_len(), 5);
}

#[test]
fn attack_vram_out_of_bounds_coordinates() {
    let mut cpu = cpu_with(&[0xCD, 0x10]);
    set(&mut cpu, RegId::Rax, 0x0C00);
    set(&mut cpu, RegId::Rcx, 65535);
    set(&mut cpu, RegId::Rdx, 65535);
    let before = cpu
        .memory
        .slice(vram::VRAM_BASE as u64, vram::VRAM_SIZE)
        .unwrap()
        .to_vec();
    assert_eq!(cpu.step(), StepOutcome::Executed);
    assert_eq!(
        cpu.memory
            .slice(vram::VRAM_BASE as u64, vram::VRAM_SIZE)
            .unwrap(),
        before
    );
    for mode in [VideoMode::Rgba64x64, VideoMode::Indexed128x128] {
        assert!(mode.address(usize::MAX, usize::MAX).is_none());
        assert!(vram::pixel(&[], mode, 0, 0).is_none());
    }
}

#[test]
fn attack_log_redaction_never_leaks_api_keys() {
    let fixture = Fixture::new();
    let key = "fixture-secret-key-no-real-credentials";
    let blocked = fixture.0.join(key);
    std::fs::write(&blocked, b"not a directory").unwrap();
    let mut state = IdeState::with_export_dir(blocked);
    *state.ai_config.api_key_mut().unwrap() = key.into();
    state.edit(|doc| doc.paste("10010000"));
    state.export_bin(); // path error contains the synthetic key
    assert!(state.active_lines().iter().all(|line| !line.contains(key)));
    assert!(state
        .active_lines()
        .iter()
        .any(|line| line.contains("[REDACTED]")));
    state.select_tab(PanelTab::SystemLogs);
    assert!(state.active_lines().iter().all(|line| !line.contains(key)));
}

#[test]
fn attack_corrupt_session_and_settings_files() {
    let fixture = Fixture::new();
    std::fs::write(fixture.0.join("account.session"), b"{invalid").unwrap();
    std::fs::write(fixture.0.join("settings.cfg"), b"invalid").unwrap();
    std::fs::write(
        fixture.0.join("ai_config.cfg"),
        vec![b' '; ra_binary_ide::security::MAX_CONFIG_BYTES + 1],
    )
    .unwrap();
    assert!(AccountManager::restore(&fixture.0).connected_user.is_none());
    let state = IdeState::with_export_dir(fixture.0.clone());
    assert!(state.account.connected_user.is_none());
    assert_eq!(state.language, Language::English);
    assert_eq!(state.theme_mode, ThemeMode::NeonMidnightDark);
    assert!(state.ai_config.api_key().is_empty());
    assert!(matches!(state.ai_session.status, AiStatus::Idle));
}
