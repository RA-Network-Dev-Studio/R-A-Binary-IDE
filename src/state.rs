//! Core application state. This module is deliberately independent of GPUI:
//! views hold it as an `Entity<IdeState>` and call `cx.notify()` after mutating
//! it. It owns the emulator and translates between editor lines and addresses.

use crate::auth::{remove_if_exists, write_local_file, AccountManager, AuthProvider};
use crate::editor::BinaryLine;
use crate::palette::ThemeMode;
use crate::project::crypto_format::{FormatError, ProjectWorkspace, RaBinFile, DEFAULT_KEY};
use crate::release::builder::{self, BuildEvent, ReleaseBuild};
use crate::translator::ai_client::{AiConfig, AiProvider, AiSession, AiStatus};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::console::{StdinBuffer, Terminal};
use crate::cpu::emulator::VRAM_BASE;
use crate::cpu::{disassemble_line, CpuEmulator, CpuFault, RegId, StepOutcome, SyscallEvent};
use crate::editor::{snippets, templates, BinaryDocument, EditorValidationError, LineStatus};
use crate::export;
use crate::i18n::{self, Language, TextKey};

/// Registers in the order the inspector lists them.
pub const REGISTER_ORDER: [RegId; 16] = [
    RegId::Rax,
    RegId::Rbx,
    RegId::Rcx,
    RegId::Rdx,
    RegId::Rsi,
    RegId::Rdi,
    RegId::Rbp,
    RegId::Rsp,
    RegId::R8,
    RegId::R9,
    RegId::R10,
    RegId::R11,
    RegId::R12,
    RegId::R13,
    RegId::R14,
    RegId::R15,
];

/// RFLAGS bits shown by the inspector, as (label, bit index).
pub const CPU_FLAGS: [(&str, u32); 5] = [("ZF", 6), ("CF", 0), ("SF", 7), ("OF", 11), ("PF", 2)];

/// Bytes shown by the RAM inspector at once.
pub const RAM_WINDOW: usize = 0x100;

/// Selectable RAM inspector windows, as (label, start address).
pub const RAM_VIEWS: [(&str, usize); 4] = [
    ("CODE", 0x0000),
    ("DATA", 0x1000),
    ("VRAM", VRAM_BASE),
    ("STACK", STACK_VIEW),
];

/// The RAM view that lists the stack instead of raw bytes.
pub const STACK_VIEW: usize = 0xFF00;

/// Instructions per frame at MAX speed, so the window stays responsive.
pub const MAX_SPEED_BATCH: usize = 10_000;
/// A batch also ends after this much program output.
const OUTPUT_BUDGET: usize = 4096;

/// Selectable execution speeds, as (label, delay per instruction in ms).
pub const SPEEDS: [(&str, u64); 3] = [("1x", 500), ("10x", 50), ("MAX", 0)];

const MAX_LOG_LINES: usize = 500;

/// Overrides where exports and saves go.
const EXPORT_DIR_VARIABLE: &str = "BINARY_IDE_EXPORT_DIR";
pub const DEFAULT_EXPORT_DIR: &str = "exports";
const BIN_FILE: &str = "program.bin";
const RA_BIN_FILE: &str = "program.ra-bin";
const EXE_FILE: &str = "program.exe";
const WORKSPACE_FILE: &str = "workspace.bs64";
/// Holds the buffer that Load replaced.
const BACKUP_FILE: &str = "autosave.bs64";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionStatus {
    Idle,
    Running,
    /// The program is blocked on a keyboard read.
    WaitingForInput,
    Paused,
    Halted,
    Error,
}

impl ExecutionStatus {
    pub fn text_key(self) -> TextKey {
        match self {
            Self::Idle => TextKey::StatusReady,
            Self::Running => TextKey::StatusRunning,
            Self::WaitingForInput => TextKey::StatusWaiting,
            Self::Paused => TextKey::StatusPaused,
            Self::Halted => TextKey::StatusHalted,
            Self::Error => TextKey::StatusError,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Template {
    EmptyBinary,
    HelloConsole,
    CounterLoop,
    PixelGradient,
    InteractiveEcho,
}

impl Template {
    pub fn name(self) -> &'static str {
        match self {
            Self::EmptyBinary => "Empty Binary",
            Self::HelloConsole => "Hello Console",
            Self::CounterLoop => "Counter Loop",
            Self::PixelGradient => "Pixel Gradient",
            Self::InteractiveEcho => "Interactive Echo",
        }
    }

    pub fn text_key(self) -> TextKey {
        match self {
            Self::EmptyBinary => TextKey::TemplateEmpty,
            Self::HelloConsole => TextKey::TemplateHello,
            Self::CounterLoop => TextKey::TemplateCounter,
            Self::PixelGradient => TextKey::TemplateGradient,
            Self::InteractiveEcho => TextKey::TemplateEcho,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::EmptyBinary => Self::HelloConsole,
            Self::HelloConsole => Self::CounterLoop,
            Self::CounterLoop => Self::PixelGradient,
            Self::PixelGradient => Self::InteractiveEcho,
            Self::InteractiveEcho => Self::EmptyBinary,
        }
    }

    pub fn document(self) -> BinaryDocument {
        match self {
            Self::EmptyBinary => templates::empty_binary(),
            Self::HelloConsole => templates::hello_console(),
            Self::CounterLoop => templates::counter_loop(),
            Self::PixelGradient => templates::pixel_gradient(),
            Self::InteractiveEcho => templates::interactive_echo(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterFormat {
    Hex,
    Bin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    ConsoleOutput,
    SystemLogs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Account,
    Settings,
    DangerZone,
}

/// The panel that takes over the Explorer column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideDrawer {
    None,
    GitHub,
    Extensions,
}

/// How a `.ra-bin` file differs from the last snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Run,
    Step,
    Back,
    Breakpoint,
    Reset,
    Translator,
}
impl ShortcutAction {
    pub const ALL: [Self; 6] = [
        Self::Run,
        Self::Step,
        Self::Back,
        Self::Breakpoint,
        Self::Reset,
        Self::Translator,
    ];
    pub fn presets(self) -> [&'static str; 3] {
        match self {
            Self::Run => ["F5", "F6", "Ctrl+F5"],
            Self::Step => ["F10", "F11", "Ctrl+F10"],
            Self::Back => ["Shift+F10", "Shift+F11", "Ctrl+Shift+F10"],
            Self::Breakpoint => ["F9", "F8", "Ctrl+F9"],
            Self::Reset => ["Ctrl+R", "Ctrl+Shift+R", "Ctrl+F12"],
            Self::Translator => ["Ctrl+P", "Ctrl+Shift+P", "Ctrl+F2"],
        }
    }
    pub fn text(self) -> TextKey {
        match self {
            Self::Run => TextKey::RunPause,
            Self::Step => TextKey::StepForward,
            Self::Back => TextKey::StepBack,
            Self::Breakpoint => TextKey::ToggleBreakpoint,
            Self::Reset => TextKey::Reset,
            Self::Translator => TextKey::ToggleTranslator,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShortcutMap {
    indices: [usize; 6],
}
impl ShortcutMap {
    pub fn key(&self, action: ShortcutAction) -> &'static str {
        action.presets()[self.indices[action as usize] % 3]
    }
    pub fn cycle(&mut self, action: ShortcutAction) {
        self.indices[action as usize] = (self.indices[action as usize] % 3 + 1) % 3;
    }
    pub fn action(&self, binding: &str) -> Option<ShortcutAction> {
        ShortcutAction::ALL
            .into_iter()
            .find(|&action| self.key(action).eq_ignore_ascii_case(binding))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DangerAction {
    Reset,
    Uninstall,
}

pub fn resolve_uninstaller(executable: &Path, exports: &Path) -> Option<PathBuf> {
    executable
        .parent()
        .map(|dir| dir.join("uninstall.exe"))
        .into_iter()
        .chain([exports.join("uninstall.exe")])
        .find(|path| path.is_file())
}

fn default_glass() -> bool { true }

#[derive(serde::Serialize, serde::Deserialize)]
struct SettingsFile {
    #[serde(default = "default_glass")]
    glass: bool,
    language: usize,
    light: bool,
    speed: u64,
    shortcuts: ShortcutMap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopMenu { Run, View }

pub struct IdeState {
    pub account: AccountManager,
    pub account_status: Option<String>,
    pub danger_status: Option<String>,
    pub shortcuts: ShortcutMap,
    pub theme_mode: ThemeMode,
    pub glass_enabled: bool,
    pub default_speed: u64,
    pub python_translator_open: bool,
    pub ai_config: AiConfig,
    pub ai_session: AiSession,
    pub ai_enhanced: bool,
    pub release_build: ReleaseBuild,
    pub danger_confirmation: Option<DangerAction>,
    pub file_menu_open: bool,
    pub chrome_menu: Option<TopMenu>,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub side_drawer: SideDrawer,
    /// The `.ra-bin` files as of the last commit.
    snapshot: BTreeMap<String, Vec<u8>>,
    pub snapshot_count: u32,
    pub status: ExecutionStatus,
    /// The interface language, which also sets the layout direction.
    pub language: Language,
    pub selected_template: Template,
    pub execution_speed_ms: u64,
    pub active_panel_tab: PanelTab,
    pub vram_window_open: bool,
    /// Screen size in multiples of 64 logical pixels: 4 or 6.
    pub gpu_zoom: u32,
    /// The display sits between the editor and inspector instead of floating.
    pub gpu_docked: bool,
    /// This run has already opened the display, or the user closed it.
    vram_popup_spent: bool,
    /// The speed to restore after leaving a graphics template.
    speed_before_graphics: Option<u64>,
    pub register_format: RegisterFormat,
    pub cpu: CpuEmulator,
    pub ram_view_base: usize,
    /// Increases on every Run, so the view can retire an older timer loop.
    pub run_generation: u64,
    /// The emulator holds a started program.
    loaded: bool,
    /// The CONSOLE tab's scrollback.
    pub terminal: Terminal,
    /// The line being typed for the program.
    pub input: StdinBuffer,
    /// Whether to carry on running once the awaited input arrives.
    resume_running: bool,
    /// The console is popped out over the workspace.
    pub console_expanded: bool,
    /// The snippets library is showing.
    pub snippets_open: bool,
    pub workspace: ProjectWorkspace,
    pub explorer_open: bool,
    pub activity_bar_expanded: bool,
    pub inspector_open: bool,
    pub project_password: String,
    /// Where Save, Load and the exporters read and write.
    pub export_dir: PathBuf,
    pub portable_mode: bool,
    pub document: BinaryDocument,
    pub editor_warning: Option<String>,
    /// Changes with every new warning, so an old dismiss timer cannot clear a
    /// newer message.
    pub warning_generation: u64,
    /// Buffers of templates that are not currently open, edits included.
    saved_documents: HashMap<Template, BinaryDocument>,
    system_logs: Vec<String>,
}

impl IdeState {
    pub fn new() -> Self {
        let executable = std::env::current_exe().expect("running executable path");
        let portable = crate::release::portable_mode(
            &executable,
            std::env::var_os("RA_PORTABLE_MODE").as_deref(),
        );
        let override_dir = std::env::var_os(EXPORT_DIR_VARIABLE)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
        #[cfg(test)]
        let override_dir = override_dir.or_else(|| {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            Some(std::env::temp_dir().join(format!(
                "ra-ide-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            )))
        });
        let dir = crate::release::data_directory(&executable, portable, override_dir)
            .expect("valid local data directory");
        let mut state = Self::with_export_dir(dir);
        state.portable_mode = portable;
        state
    }

    pub fn with_export_dir(dir: PathBuf) -> Self {
        let mut state = Self {
            account: AccountManager::restore(&dir),
            account_status: None,
            danger_status: None,
            shortcuts: ShortcutMap::default(),
            theme_mode: ThemeMode::NeonMidnightDark,
            glass_enabled: true,
            default_speed: SPEEDS[0].1,
            python_translator_open: false,
            ai_config: AiConfig::restore(&dir),
            ai_session: AiSession::default(),
            ai_enhanced: false,
            release_build: ReleaseBuild::default(),
            danger_confirmation: None,
            file_menu_open: false,
            chrome_menu: None,
            settings_open: false,
            settings_tab: SettingsTab::Settings,
            side_drawer: SideDrawer::None,
            snapshot: BTreeMap::new(),
            snapshot_count: 0,
            status: ExecutionStatus::Idle,
            language: Language::default(),
            selected_template: Template::EmptyBinary,
            execution_speed_ms: SPEEDS[0].1,
            active_panel_tab: PanelTab::ConsoleOutput,
            vram_window_open: false,
            gpu_zoom: 4,
            gpu_docked: false,
            vram_popup_spent: false,
            speed_before_graphics: None,
            register_format: RegisterFormat::Hex,
            cpu: CpuEmulator::new(),
            ram_view_base: 0,
            run_generation: 0,
            loaded: false,
            terminal: Terminal::default(),
            input: StdinBuffer::default(),
            resume_running: false,
            console_expanded: false,
            snippets_open: false,
            workspace: default_workspace(),
            explorer_open: true,
            activity_bar_expanded: false,
            inspector_open: true,
            project_password: DEFAULT_KEY.into(),
            export_dir: dir,
            portable_mode: false,
            document: Template::EmptyBinary.document(),
            editor_warning: None,
            warning_generation: 0,
            saved_documents: HashMap::new(),
            system_logs: vec![
                "[boot] workspace initialised".to_string(),
                "[boot] empty binary document opened".to_string(),
            ],
        };
        for line in [
            "R&A Binary IDE 64-Bit Environment :: x86-64 virtual machine shell",
            "Stage 14: security-hardened emulator, native Windows exports, release suite and Python assistant ready.",
            "Click the editor and type 0 / 1, or pick a template.",
        ] {
            state.print(line);
        }
        state.sync_program(0);
        state.snapshot = state.current_ra_bins();
        state.restore_settings();
        state
    }

    /// The interface text for `key` in the current language.
    pub fn t(&self, key: TextKey) -> &'static str {
        i18n::text(self.language, key)
    }

    pub fn is_rtl(&self) -> bool {
        self.language.is_rtl()
    }

    pub fn cycle_language(&mut self) {
        self.set_language(self.language.next());
    }

    fn restore_settings(&mut self) {
        if let Ok(bytes) = crate::security::read_bounded(
            &self.export_dir.join("settings.cfg"),
            crate::security::MAX_CONFIG_BYTES,
        ) {
            match serde_json::from_slice::<SettingsFile>(&bytes) {
                Ok(cfg) => {
                    self.language = Language::ALL.get(cfg.language).copied().unwrap_or_default();
                    self.glass_enabled = cfg.glass;
                    self.theme_mode = if cfg.light {
                        ThemeMode::FrostedIceLight
                    } else {
                        ThemeMode::NeonMidnightDark
                    };
                    if SPEEDS.iter().any(|&(_, speed)| speed == cfg.speed) {
                        self.default_speed = cfg.speed;
                        self.execution_speed_ms = cfg.speed;
                    }
                    self.shortcuts = cfg.shortcuts;
                }
                Err(_) => self.log("[config] Invalid settings file; using defaults"),
            }
        }
    }
    fn persist_settings(&mut self) {
        let cfg = SettingsFile {
            glass: self.glass_enabled,
            language: self.language as usize,
            light: self.theme_mode == ThemeMode::FrostedIceLight,
            speed: self.default_speed,
            shortcuts: self.shortcuts.clone(),
        };
        let result = (|| -> anyhow::Result<()> {
            write_local_file(
                &self.export_dir,
                "settings.cfg",
                &serde_json::to_vec_pretty(&cfg)?,
            )
        })();
        if let Err(e) = result {
            self.log(format!("[config] {e}"));
        }
    }
    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.persist_settings();
    }
    pub fn toggle_glass(&mut self) {
        self.glass_enabled = !self.glass_enabled;
        self.persist_settings();
    }
    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme_mode = theme;
        self.persist_settings();
    }
    pub fn toggle_theme(&mut self) {
        self.set_theme(self.theme_mode.toggled());
    }
    pub fn set_default_speed(&mut self, speed: u64) {
        self.default_speed = speed;
        self.set_speed(speed);
        self.persist_settings();
    }
    pub fn cycle_shortcut(&mut self, action: ShortcutAction) {
        self.shortcuts.cycle(action);
        self.persist_settings();
    }
    pub fn reset_shortcuts(&mut self) {
        self.shortcuts = ShortcutMap::default();
        self.persist_settings();
    }
    pub fn execute_shortcut(&mut self, action: ShortcutAction) {
        match action {
            ShortcutAction::Run => self.toggle_run(),
            ShortcutAction::Step => self.step(),
            ShortcutAction::Back => self.step_back(),
            ShortcutAction::Breakpoint => self.toggle_breakpoint_at_cursor(),
            ShortcutAction::Reset => self.reset(),
            ShortcutAction::Translator => self.toggle_python_translator(),
        }
    }
    pub fn toggle_python_translator(&mut self) {
        self.python_translator_open = !self.python_translator_open;
    }
    pub fn set_ai_provider(&mut self, provider: AiProvider) {
        if self.ai_config.provider != provider {
            self.ai_config.provider = provider;
            self.ai_session.invalidate();
            self.save_ai_config();
        }
    }
    pub fn save_ai_config(&mut self) {
        if let Err(e) = self.ai_config.save(&self.export_dir) {
            self.ai_session.status = AiStatus::Error(self.ai_config.redact(e.to_string()));
        }
    }
    pub fn refine_with_ai(&mut self) {
        if let Err(e) = self.ai_config.save(&self.export_dir) {
            self.ai_session.status = AiStatus::Error(self.ai_config.redact(e.to_string()));
            return;
        }
        self.ai_session.start(
            &self.ai_config,
            &self.document,
            crate::translator::decompiler::decompile(&self.document).code,
        );
    }
    pub fn demo_sign_in(&mut self, provider: AuthProvider) {
        let result = self.account.demo_sign_in(&self.export_dir, provider);
        self.auth_result(result);
    }
    pub fn oauth_sign_in(&mut self, provider: AuthProvider) {
        self.account_status = None;
        if let Err(e) = self.account.start(provider) {
            self.account_status = Some(self.t(TextKey::OAuthConfig).into());
            let _ = e;
            self.log(format!("[auth] {}", self.t(TextKey::OAuthConfig)));
        }
    }
    pub fn poll_account(&mut self) -> bool {
        if let Some(result) = self.account.poll(&self.export_dir) {
            self.auth_result(result);
            true
        } else {
            false
        }
    }
    fn auth_result(&mut self, result: anyhow::Result<()>) {
        match result {
            Ok(()) => {
                self.account_status = None;
                self.log("[auth] session connected");
            }
            Err(e) => {
                self.account_status = Some(self.t(TextKey::OAuthFailed).into());
                let _ = e;
                self.log("[auth] OAuth or session operation failed");
            }
        }
    }
    pub fn sign_out(&mut self) {
        self.account_status = None;
        match self.account.sign_out(&self.export_dir) {
            Ok(()) => self.log("[auth] signed out"),
            Err(e) => self.log(format!("[auth] {e}")),
        }
    }
    pub fn confirm_danger(&mut self, action: DangerAction) -> bool {
        if self.danger_confirmation == Some(action) {
            self.danger_confirmation = None;
            true
        } else {
            self.danger_confirmation = Some(action);
            false
        }
    }
    pub fn factory_reset(&mut self) {
        if !self.confirm_danger(DangerAction::Reset) {
            return;
        }
        if let Err(e) = self
            .account
            .sign_out(&self.export_dir)
            .and_then(|_| remove_if_exists(&self.export_dir.join("settings.cfg")))
            .and_then(|_| remove_if_exists(&self.export_dir.join("ai_config.cfg")))
        {
            self.log(format!("[danger] {e}"));
            return;
        }
        let generation = self.run_generation.wrapping_add(1);
        let dir = self.export_dir.clone();
        let portable = self.portable_mode;
        let build = std::mem::take(&mut self.release_build);
        *self = Self::with_export_dir(dir);
        self.portable_mode = portable;
        self.release_build = build;
        self.run_generation = generation;
        self.settings_open = true;
        self.settings_tab = SettingsTab::DangerZone;
        self.log("[danger] factory reset complete");
    }
    pub fn launch_uninstaller(&mut self) -> bool {
        if !self.confirm_danger(DangerAction::Uninstall) {
            return false;
        }
        let path = std::env::current_exe()
            .ok()
            .and_then(|exe| resolve_uninstaller(&exe, &self.export_dir));
        let Some(path) = path else {
            self.danger_status = Some(self.t(TextKey::UninstallerMissing).into());
            self.log(format!("[danger] {}", self.t(TextKey::UninstallerMissing)));
            self.active_panel_tab = PanelTab::SystemLogs;
            return false;
        };
        self.danger_status = None;
        self.log("[danger] launching uninstaller...");
        let mut command = std::process::Command::new(path);
        command.arg("--purge");
        if self.portable_mode {
            command.arg("--portable");
        }
        match command.spawn() {
            Ok(_) => true,
            Err(e) => {
                self.danger_status = Some(e.to_string());
                self.log(format!("[danger] {e}"));
                false
            }
        }
    }

    /// Lines belonging to the currently selected console tab.
    pub fn active_lines(&self) -> &[String] {
        match self.active_panel_tab {
            PanelTab::ConsoleOutput => self.terminal.text(),
            PanelTab::SystemLogs => &self.system_logs,
        }
    }

    fn print(&mut self, line: impl Into<String>) {
        self.terminal.print(self.ai_config.redact(line.into()));
    }

    fn log(&mut self, line: impl Into<String>) {
        push_capped(&mut self.system_logs, self.ai_config.redact(line.into()));
    }

    /// Applies an edit to the document. A rejected edit becomes a warning.
    pub fn edit(
        &mut self,
        action: impl FnOnce(&mut BinaryDocument) -> Result<(), EditorValidationError>,
    ) {
        // Where RIP sits inside the marked line, which may hold several
        // instructions.
        let inside = self.offset_in_marked_line();
        match action(&mut self.document) {
            Ok(()) => {
                self.editor_warning = None;
                match self.status {
                    // A stopped program starts over with the edited code. A
                    // session that only hit a typing error carries on.
                    ExecutionStatus::Error | ExecutionStatus::Halted => {
                        if self.loaded && !self.cpu.is_finished() {
                            self.status = ExecutionStatus::Paused;
                        } else {
                            self.status = ExecutionStatus::Idle;
                            self.loaded = false;
                        }
                    }
                    ExecutionStatus::Running | ExecutionStatus::WaitingForInput => {
                        self.status = ExecutionStatus::Paused;
                        self.log("[exec] edit while running -> PAUSED");
                    }
                    ExecutionStatus::Idle | ExecutionStatus::Paused => {}
                }
                self.sync_program(inside);
            }
            Err(error) => {
                self.editor_warning = Some(error.to_string());
                self.warning_generation += 1;
            }
        }
    }

    /// Clears the warning if it is still the one from `generation`.
    pub fn dismiss_warning(&mut self, generation: u64) -> bool {
        let current = generation == self.warning_generation && self.editor_warning.is_some();
        if current {
            self.editor_warning = None;
        }
        current
    }

    fn offset_in_marked_line(&self) -> u64 {
        match self.document.active_exec_line {
            Some(line) if self.loaded => {
                let start = self.document.parsed_lines()[line].offset_bytes as u64;
                self.cpu.regs.rip.saturating_sub(start)
            }
            _ => 0,
        }
    }

    /// Mirrors the document into RAM, keeping registers, and keeps RIP at the
    /// same place in the marked line. Mid-session, unfinished code is not
    /// patched in.
    fn sync_program(&mut self, inside: u64) {
        if self.loaded && self.document.to_machine_bytes().is_err() {
            return;
        }
        if let Err(fault) = self.cpu.patch_program(&self.document.complete_program()) {
            self.print(format!("error: {fault}"));
            return;
        }
        if self.loaded {
            if let Some(line) = self.document.active_exec_line {
                let parsed = &self.document.parsed_lines()[line];
                let inside = if inside < parsed.bytes.len() as u64 {
                    inside
                } else {
                    0
                };
                self.cpu.regs.rip = parsed.offset_bytes as u64 + inside;
            }
        }
    }

    fn fail(&mut self, message: String) {
        self.status = ExecutionStatus::Error;
        self.print(format!("error: {message}"));
        self.log(format!("[exec] status -> ERROR ({message})"));
    }

    /// Makes the emulator ready to execute, loading the program if this is a
    /// new session. Reports why if the document cannot be executed.
    fn prepare(&mut self) -> bool {
        let bytes = match self.document.to_machine_bytes() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.fail(error.to_string());
                return false;
            }
        };
        if bytes.is_empty() {
            self.document.active_exec_line = None;
            self.status = ExecutionStatus::Halted;
            self.print("nothing to execute");
            return false;
        }
        if !self.loaded || self.cpu.is_finished() {
            if let Err(fault) = self.cpu.load_program(&bytes) {
                self.fail(fault.to_string());
                return false;
            }
            self.loaded = true;
            self.cpu.clear_input();
            self.input.clear();
            self.terminal.end_session();
            self.vram_popup_spent = false;
        }
        self.sync_breakpoints();
        true
    }

    fn sync_breakpoints(&mut self) {
        let parsed = self.document.parsed_lines();
        self.cpu.breakpoints = parsed
            .iter()
            .enumerate()
            .filter(|(index, line)| {
                line.status == LineStatus::Complete && self.document.has_breakpoint(*index)
            })
            .map(|(_, line)| line.offset_bytes as u64)
            .collect();
    }

    /// The editor line holding the byte at `address`.
    fn line_at(&self, address: u64) -> Option<usize> {
        self.document.parsed_lines().iter().position(|line| {
            let start = line.offset_bytes as u64;
            line.status == LineStatus::Complete
                && (start..start + line.bytes.len() as u64).contains(&address)
        })
    }

    /// Moves the execution marker to RIP. There is none once the program has
    /// stopped normally, or while RIP is outside the editor's code.
    fn mark_rip(&mut self) {
        self.document.active_exec_line = if self.status == ExecutionStatus::Halted {
            None
        } else {
            self.line_at(self.cpu.regs.rip)
        };
    }

    fn halt(&mut self) {
        self.status = ExecutionStatus::Halted;
        let count = self.cpu.instruction_count;
        self.print(format!("halted after {count} instruction(s)"));
        self.log("[exec] status -> HALTED");
    }

    /// Appends `data`, which ends at the emulator's current output position.
    fn write_stdout(&mut self, data: &[u8]) {
        let first = self.cpu.output_len - data.len() as u64;
        self.terminal.write(first, data);
    }

    /// Removes program output written at or after `length`.
    fn rewind_stdout(&mut self, length: u64) {
        self.terminal.rewind(length);
    }

    /// Applies one step's outcome. Returns the number of bytes written.
    fn apply(&mut self, outcome: StepOutcome) -> usize {
        self.show_first_vram_write();
        match outcome {
            StepOutcome::Executed => {}
            StepOutcome::Syscall(SyscallEvent::Write { data, .. }) => {
                self.write_stdout(&data);
                return data.len().max(1);
            }
            StepOutcome::Syscall(SyscallEvent::Read { data, echo }) => {
                self.log(format!("[syscall] read {} byte(s)", data.len()));
                if echo {
                    self.write_stdout(&data);
                    return data.len();
                }
            }
            StepOutcome::WaitingForStdin { buf_addr, max_len } => {
                self.resume_running = self.status == ExecutionStatus::Running;
                self.status = ExecutionStatus::WaitingForInput;
                self.active_panel_tab = PanelTab::ConsoleOutput;
                self.log(format!(
                    "[stdin] waiting: up to {max_len} byte(s) to {buf_addr:#06x}"
                ));
            }
            StepOutcome::Syscall(SyscallEvent::Exit { code }) => {
                self.print(format!("program exited with code {code}"));
                self.halt();
            }
            StepOutcome::Syscall(SyscallEvent::Failed { number }) => {
                self.log(format!("[syscall] number {number} failed"));
                return 1;
            }
            StepOutcome::Halted => self.halt(),
            StepOutcome::BreakpointHit => {
                self.status = ExecutionStatus::Paused;
                let rip = self.cpu.regs.rip;
                let message = match self.line_at(rip) {
                    Some(line) if self.cpu.breakpoints.contains(&rip) => {
                        format!("[DBG] Breakpoint hit at {rip:#06X} (Line {})", line + 1)
                    }
                    _ => format!("[DBG] INT3 trap, stopped at {rip:#06X}"),
                };
                self.print(message);
            }
            StepOutcome::Fault(fault) => self.fault(fault),
        }
        0
    }

    fn fault(&mut self, fault: CpuFault) {
        self.fail(format!("CPU fault: {fault}"));
    }

    /// Starts continuous execution; the view then calls `tick` on a timer.
    pub fn run(&mut self) {
        if self.status == ExecutionStatus::Running {
            self.print("run: already running");
            return;
        }
        if self.status == ExecutionStatus::WaitingForInput {
            self.log("[stdin] still waiting for input");
            return;
        }
        let resuming = self.status == ExecutionStatus::Paused && self.loaded;
        if !self.prepare() {
            return;
        }
        if resuming {
            self.cpu.resume_from_breakpoint();
        }
        self.status = ExecutionStatus::Running;
        self.run_generation += 1;
        self.mark_rip();
        self.print("run: started");
        self.log("[exec] status -> RUNNING");
    }

    /// Executes up to `limit` instructions while running. Returns whether the
    /// program is still running afterwards.
    pub fn tick(&mut self, limit: usize) -> bool {
        if self.status != ExecutionStatus::Running {
            return false;
        }
        self.sync_breakpoints();
        let mut output = 0;
        for _ in 0..limit {
            let outcome = self.cpu.step();
            output += self.apply(outcome);
            if self.status == ExecutionStatus::Running && self.cpu.is_finished() {
                self.halt();
            }
            if self.status != ExecutionStatus::Running || output >= OUTPUT_BUDGET {
                break;
            }
        }
        self.mark_rip();
        self.status == ExecutionStatus::Running
    }

    pub fn pause(&mut self) {
        if matches!(
            self.status,
            ExecutionStatus::Running | ExecutionStatus::WaitingForInput
        ) {
            self.status = ExecutionStatus::Paused;
            self.log("[exec] status -> PAUSED");
        }
    }

    /// Whether keystrokes in the console go to the program.
    pub fn accepts_input(&self) -> bool {
        matches!(
            self.status,
            ExecutionStatus::Running | ExecutionStatus::WaitingForInput
        )
    }

    pub fn type_char(&mut self, c: char) {
        if self.accepts_input() {
            self.input.push(c);
        }
    }

    pub fn backspace_input(&mut self) {
        if self.accepts_input() {
            self.input.backspace();
        }
    }

    /// Types `text`, pressing Enter at each newline.
    pub fn paste_input(&mut self, text: &str) {
        for c in text.chars().take(crate::cpu::emulator::MAX_STDIN_BYTES) {
            if c == '\n' {
                self.submit_input();
            } else {
                self.type_char(c);
            }
        }
    }

    /// Enter: queues the typed line and completes a waiting read. While the
    /// program is running the line is kept for its next read.
    pub fn submit_input(&mut self) {
        if !self.accepts_input() {
            return;
        }
        let line = self.input.take_line();
        self.cpu.push_input(&line);
        if self.status != ExecutionStatus::WaitingForInput {
            return;
        }
        self.status = ExecutionStatus::Paused;
        self.cpu.resume_from_breakpoint();
        let outcome = self.cpu.step();
        self.apply(outcome);
        if self.status == ExecutionStatus::Paused {
            if self.cpu.is_finished() {
                self.halt();
            } else if self.resume_running {
                self.status = ExecutionStatus::Running;
                // Tells the view to start a new timer loop.
                self.run_generation += 1;
            }
        }
        self.mark_rip();
    }

    /// Ctrl+C in the console.
    pub fn abort(&mut self) {
        if !self.accepts_input() {
            return;
        }
        self.cpu.abort();
        self.cpu.clear_input();
        self.input.clear();
        self.status = ExecutionStatus::Halted;
        self.print("^C");
        self.print("program aborted");
        self.log("[exec] status -> HALTED (Ctrl+C)");
        self.mark_rip();
    }

    pub fn toggle_console_expanded(&mut self) {
        self.console_expanded = !self.console_expanded;
    }

    /// Executes exactly one instruction.
    pub fn step(&mut self) {
        if self.status == ExecutionStatus::WaitingForInput {
            self.log("[stdin] still waiting for input");
            return;
        }
        let stopped = self.loaded && self.cpu.is_finished();
        if stopped || (self.status == ExecutionStatus::Halted && self.loaded) {
            self.print("step: program has stopped, press Reset");
            return;
        }
        if !self.prepare() {
            return;
        }
        let rip = self.cpu.regs.rip;
        if let Ok(instruction) = self.cpu.peek() {
            let bytes = self.cpu.memory.slice(rip, instruction.len).unwrap_or(&[]);
            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            let text = disassemble_line(bytes, rip);
            self.print(format!("step: {rip:#06x}  {}  {text}", hex.join(" ")));
        }
        self.status = ExecutionStatus::Paused;
        self.cpu.resume_from_breakpoint();
        let outcome = self.cpu.step();
        self.apply(outcome);
        if self.status == ExecutionStatus::Paused && self.cpu.is_finished() {
            self.halt();
        }
        self.mark_rip();
        self.log(format!("[exec] rip -> {:#06x}", self.cpu.regs.rip));
    }

    pub fn can_step_back(&self) -> bool {
        self.loaded && !self.cpu.history.is_empty()
    }

    /// Rewinds one instruction, pausing a running program.
    pub fn step_back(&mut self) {
        self.pause();
        if !self.can_step_back() {
            self.log("[DBG] step back: no history");
            return;
        }
        self.cpu.step_back();
        self.rewind_stdout(self.cpu.output_len);
        if self.cpu.instruction_count == 0 {
            // Back to the start, which has no execution marker.
            self.status = ExecutionStatus::Idle;
            self.loaded = false;
            self.document.active_exec_line = None;
        } else {
            self.status = ExecutionStatus::Paused;
            self.mark_rip();
        }
        self.log(format!(
            "[DBG] step back -> step {} at {:#06x}",
            self.cpu.instruction_count, self.cpu.regs.rip
        ));
    }

    /// F5: pause a running program, otherwise run.
    pub fn toggle_run(&mut self) {
        if self.accepts_input() {
            self.pause();
        } else {
            self.run();
        }
    }

    /// F9.
    pub fn toggle_breakpoint_at_cursor(&mut self) {
        let line = self.document.cursor_line();
        self.document.toggle_breakpoint(line);
    }

    fn reset_machine(&mut self) {
        self.status = ExecutionStatus::Idle;
        self.loaded = false;
        self.cpu.clear_input();
        self.input.clear();
        self.terminal.end_session();
        self.vram_popup_spent = false;
        self.document.active_exec_line = None;
        if let Err(fault) = self.cpu.load_program(&self.document.complete_program()) {
            self.print(format!("error: {fault}"));
        }
    }

    pub fn reset(&mut self) {
        self.reset_machine();
        self.print("reset: machine state cleared");
        self.log("[exec] status -> IDLE");
    }

    pub fn set_ram_view(&mut self, base: usize) {
        self.ram_view_base = base;
    }

    pub fn set_speed(&mut self, milliseconds: u64) {
        self.speed_before_graphics = None;
        self.execution_speed_ms = milliseconds;
        self.log(format!("[config] step delay = {milliseconds} ms"));
    }

    pub fn cycle_template(&mut self) {
        self.load_template(self.selected_template.next());
    }

    /// Opens a template. The buffer being left is kept, so no edits are lost.
    pub fn load_template(&mut self, template: Template) {
        if self.workspace.active.is_some() {
            self.leave_workspace_file();
        }
        if template == self.selected_template {
            return;
        }
        let next = self
            .saved_documents
            .remove(&template)
            .unwrap_or_else(|| template.document());
        let previous = std::mem::replace(&mut self.document, next);
        self.saved_documents
            .insert(self.selected_template, previous);
        self.selected_template = template;
        // Drawing thousands of pixels needs MAX speed to be watchable.
        if template == Template::PixelGradient {
            self.speed_before_graphics = Some(self.execution_speed_ms);
            self.execution_speed_ms = SPEEDS[2].1;
        } else if let Some(speed) = self.speed_before_graphics.take() {
            self.execution_speed_ms = speed;
        }
        self.editor_warning = None;
        self.reset_machine();
        self.log(format!("[config] template = {}", template.name()));
    }

    pub fn set_register_format(&mut self, format: RegisterFormat) {
        self.register_format = format;
    }

    pub fn select_tab(&mut self, tab: PanelTab) {
        self.active_panel_tab = tab;
    }

    pub fn toggle_vram(&mut self) {
        self.vram_window_open = !self.vram_window_open;
        if !self.vram_window_open {
            self.vram_popup_spent = true;
        }
    }

    /// Opens the display the first time a run draws something.
    fn show_first_vram_write(&mut self) {
        if !self.vram_popup_spent && self.cpu.gpu.vram_write_count > 0 {
            self.vram_popup_spent = true;
            self.vram_window_open = true;
        }
    }

    /// Width and height of the displayed screen, in logical pixels.
    pub fn screen_extent(&self) -> f32 {
        (64 * self.gpu_zoom) as f32
    }

    pub fn toggle_gpu_dock(&mut self) {
        self.gpu_docked = !self.gpu_docked;
    }

    pub fn clear_vram(&mut self) {
        self.cpu.clear_vram();
        self.log("[gpu] VRAM cleared, step history discarded");
    }

    /// Esc closes one layer, the topmost first.
    pub fn escape(&mut self) {
        if self.chrome_menu.take().is_some() {
            return;
        }
        if self.file_menu_open {
            self.file_menu_open = false;
        } else if self.settings_open {
            self.close_settings();
        } else if self.python_translator_open {
            self.python_translator_open = false;
        } else if self.console_expanded {
            self.console_expanded = false;
        } else if self.snippets_open {
            self.snippets_open = false;
        } else if self.vram_window_open {
            self.toggle_vram();
        } else {
            self.side_drawer = SideDrawer::None;
        }
    }

    // ----- menus, modal and side drawers -----

    pub fn toggle_chrome_menu(&mut self, menu: TopMenu) {
        self.chrome_menu = if self.chrome_menu == Some(menu) { None } else { Some(menu) };
        self.file_menu_open = false;
    }

    pub fn toggle_file_menu(&mut self) {
        self.chrome_menu = None;
        self.file_menu_open = !self.file_menu_open;
    }

    pub fn close_file_menu(&mut self) {
        self.file_menu_open = false;
    }

    pub fn toggle_settings(&mut self) {
        self.file_menu_open = false;
        self.danger_confirmation = None;
        self.settings_open = !self.settings_open;
        if self.settings_open {
            self.settings_tab = SettingsTab::Settings;
        }
    }

    pub fn open_account(&mut self) {
        self.file_menu_open = false;
        self.settings_open = true;
        self.danger_confirmation = None;
        self.settings_tab = SettingsTab::Account;
    }

    pub fn select_settings_tab(&mut self, tab: SettingsTab) {
        self.danger_confirmation = None;
        self.settings_tab = tab;
    }

    pub fn close_settings(&mut self) {
        self.danger_confirmation = None;
        self.settings_open = false;
    }

    /// With a drawer covering the column, this brings the Explorer back.
    pub fn toggle_explorer(&mut self) {
        if self.side_drawer == SideDrawer::None {
            self.explorer_open = !self.explorer_open;
        } else {
            self.side_drawer = SideDrawer::None;
            self.explorer_open = true;
        }
    }

    pub fn toggle_side_drawer(&mut self, drawer: SideDrawer) {
        self.side_drawer = if self.side_drawer == drawer {
            SideDrawer::None
        } else {
            drawer
        };
    }

    pub fn toggle_activity_bar(&mut self) {
        self.activity_bar_expanded = !self.activity_bar_expanded;
    }

    // ----- snippets -----

    pub fn toggle_snippets(&mut self) {
        self.snippets_open = !self.snippets_open;
    }

    /// Inserts the snippet at `index` of the library at the cursor line.
    pub fn insert_snippet(&mut self, index: usize) {
        let Some(snippet) = snippets::library().into_iter().nth(index) else {
            return;
        };
        self.edit(|document| snippet.insert_into(document));
        let last = self.document.cursor_line() + 1;
        let first = last + 1 - snippet.bit_lines.len();
        self.announce(format!(
            "inserted snippet \"{}\": {} bytes on lines {first}-{last}",
            snippet.name,
            snippet.byte_len()
        ));
    }

    // ----- files -----

    /// Shows a message in the CONSOLE tab and records it in the logs.
    fn announce(&mut self, message: String) {
        self.active_panel_tab = PanelTab::ConsoleOutput;
        self.log(format!("[file] {message}"));
        self.print(message);
    }

    fn report_failure(&mut self, action: &str, error: impl std::fmt::Display) {
        self.announce(format!("error: {action} failed: {error}"));
    }

    fn export_path(&self, file: &str) -> PathBuf {
        let path = self.export_dir.join(file);
        std::path::absolute(&path).unwrap_or(path)
    }

    /// The document as exportable code, or None after saying why not.
    fn exportable_code(&mut self, action: &str) -> Option<Vec<u8>> {
        match self.document.to_machine_bytes() {
            Ok(code) if code.is_empty() => {
                self.report_failure(action, "there is no code to export");
                None
            }
            Ok(code) => Some(code),
            Err(error) => {
                self.report_failure(action, error);
                None
            }
        }
    }

    pub fn export_bin(&mut self) {
        let Some(code) = self.exportable_code("Export .BIN") else {
            return;
        };
        let path = self.export_path(BIN_FILE);
        match export::export_raw_bin(&path, &code) {
            Ok(()) => self.announce(format!(
                "exported {} bytes to {}",
                code.len(),
                path.display()
            )),
            Err(error) => self.report_failure("Export .BIN", error),
        }
    }

    pub fn build_release_suite(&mut self) {
        self.active_panel_tab = PanelTab::ConsoleOutput;
        if self.release_build.pending() {
            return;
        }
        let output = self.export_path("release");
        let result =
            builder::project_root().and_then(|root| self.release_build.start(root, output));
        match result {
            Ok(()) => self.announce(format!("[release] {}", self.t(TextKey::ReleaseBuilding))),
            Err(error) => self.report_failure(self.t(TextKey::BuildReleaseSuite), error),
        }
    }

    pub fn poll_release_build(&mut self) -> bool {
        let events = self.release_build.poll();
        let changed = !events.is_empty();
        for event in events {
            match event {
                BuildEvent::Line(line) => self.print(format!("[cargo] {line}")),
                BuildEvent::Artifact { name, bytes } => {
                    self.announce(format!("[release] {name}: {bytes} bytes"))
                }
                BuildEvent::Finished(Ok(path)) => self.announce(format!(
                    "[release] {}: {}",
                    self.t(TextKey::ReleaseBuilt),
                    path.display()
                )),
                BuildEvent::Finished(Err(error)) => {
                    self.report_failure(self.t(TextKey::BuildReleaseSuite), error)
                }
            }
        }
        changed
    }

    pub fn build_exe(&mut self) {
        let Some(code) = self.exportable_code("Build .EXE") else {
            return;
        };
        let path = self.export_path(EXE_FILE);
        match export::export_windows_exe(&path, &code) {
            Ok(size) => {
                let entry = export::pe64::IMAGE_BASE + u64::from(export::pe64::ENTRY_RVA);
                let user = entry + export::pe64::USER_CODE_OFFSET as u64;
                self.announce(format!(
                    "built PE32+ {size} bytes, entry {entry:#X}, {} bytes of code at {user:#X}: {}",
                    code.len(),
                    path.display()
                ));
                for (problem, line) in export::windows_incompatibilities(&self.document) {
                    self.print(format!("warning: line {line}: {problem}"));
                }
            }
            Err(error) => self.report_failure("Build .EXE", error),
        }
    }

    pub fn save_workspace(&mut self) {
        let path = self.export_path(WORKSPACE_FILE);
        match export::save_binary_source(&path, &self.document) {
            Ok(()) => self.announce(format!(
                "saved {} line(s) to {}",
                self.document.lines().len(),
                path.display()
            )),
            Err(error) => self.report_failure("Save", error),
        }
    }

    /// Replaces the open buffer with the saved workspace.
    pub fn load_workspace(&mut self) {
        let path = self.export_path(WORKSPACE_FILE);
        match export::load_binary_source(&path) {
            Ok(document) => self.replace_document(document, &path),
            Err(error) => self.report_failure("Load", error),
        }
    }

    fn replace_document(&mut self, document: BinaryDocument, source: &Path) {
        // Unsaved work is backed up first, and kept if that is not possible.
        let current = export::format_binary_source(&self.document);
        let has_work = self.document.lines().iter().any(|l| !l.bits().is_empty());
        if has_work && current != export::format_binary_source(&document) {
            let backup = self.export_path(BACKUP_FILE);
            if let Err(error) = export::save_binary_source(&backup, &self.document) {
                self.report_failure("Load (could not back up the open buffer)", error);
                return;
            }
            self.announce(format!("previous buffer backed up to {}", backup.display()));
        }
        self.document = document;
        self.editor_warning = None;
        self.reset_machine();
        self.announce(format!(
            "loaded {} line(s) from {}",
            self.document.lines().len(),
            source.display()
        ));
    }

    pub fn save_ra_bin_to_disk(&mut self) {
        let path = self.export_path(RA_BIN_FILE);
        let bytes = to_ra_bin(RA_BIN_FILE, &self.document).to_bytes();
        let written = crate::auth::write_local_file(
            path.parent().unwrap_or(Path::new(".")),
            RA_BIN_FILE,
            &bytes,
        );
        match written {
            Ok(()) => self.announce(format!("saved {}", path.display())),
            Err(error) => self.report_failure("Save .ra-bin", error),
        }
    }

    /// Loads into the template buffer, so an open workspace file keeps its code.
    pub fn load_ra_bin_from_disk(&mut self) {
        let path = self.export_path(RA_BIN_FILE);
        let loaded =
            crate::security::read_bounded(&path, crate::project::crypto_format::MAX_FILE_BYTES)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    RaBinFile::from_bytes(&bytes)
                        .and_then(|file| to_document(&file))
                        .map_err(|e| format!("{e:?}"))
                });
        match loaded {
            Ok(document) => {
                if self.workspace.active.is_some() {
                    self.leave_workspace_file();
                }
                if self.workspace.active.is_none() {
                    self.replace_document(document, &path);
                }
            }
            Err(error) => self.report_failure("Load .ra-bin", error),
        }
    }

    /// Clears the lines of the currently selected console tab.
    pub fn clear_console(&mut self) {
        match self.active_panel_tab {
            PanelTab::ConsoleOutput => {
                self.terminal.clear();
            }
            PanelTab::SystemLogs => self.system_logs.clear(),
        }
    }
}

fn push_capped<T>(lines: &mut Vec<T>, line: T) {
    lines.push(line);
    if lines.len() > MAX_LOG_LINES {
        lines.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::document::BinaryLine;

    fn counter() -> IdeState {
        let mut state = IdeState::new();
        state.load_template(Template::CounterLoop);
        state
    }

    #[test]
    fn run_pause_reset_update_status() {
        let mut state = counter();
        state.run();
        assert_eq!(state.status, ExecutionStatus::Running);
        assert_eq!(state.document.active_exec_line, Some(0));
        state.pause();
        assert_eq!(state.status, ExecutionStatus::Paused);
        state.reset();
        assert_eq!(state.status, ExecutionStatus::Idle);
        assert_eq!(state.document.active_exec_line, None);
    }

    #[test]
    fn step_follows_control_flow_and_halts() {
        let mut state = counter();
        state.step();
        assert_eq!(state.document.active_exec_line, Some(1));
        assert_eq!(state.cpu.regs.rip, 2);
        // mov, inc, dec, jnz: the taken branch marks the loop body again.
        for _ in 0..4 {
            state.step();
        }
        assert_eq!(state.document.active_exec_line, Some(2));
        for _ in 0..100 {
            state.step();
        }
        assert_eq!(state.status, ExecutionStatus::Halted);
        assert_eq!(state.document.active_exec_line, None);
        assert_eq!(state.cpu.regs.rip, 15);
        assert_eq!(state.cpu.regs.get(RegId::Rax), 10);
        state.reset();
        assert_eq!(state.cpu.regs.rip, 0);
        assert_eq!(state.cpu.regs.get(RegId::Rax), 0);
    }

    fn run_to_stop(state: &mut IdeState) {
        state.run();
        for _ in 0..1000 {
            if !state.tick(MAX_SPEED_BATCH) {
                return;
            }
        }
        panic!("still running");
    }

    #[test]
    fn every_template_runs_without_faults() {
        for template in [
            Template::EmptyBinary,
            Template::HelloConsole,
            Template::CounterLoop,
            Template::PixelGradient,
        ] {
            let mut state = IdeState::new();
            state.load_template(template);
            run_to_stop(&mut state);
            assert_eq!(state.status, ExecutionStatus::Halted, "{}", template.name());
            match template {
                Template::EmptyBinary => {}
                // Waits for keyboard input, so it has its own test.
                Template::InteractiveEcho => unreachable!(),
                Template::HelloConsole => {
                    assert!(state.active_lines().iter().any(|line| line == "HELLO"));
                }
                Template::CounterLoop => assert_eq!(state.cpu.regs.get(RegId::Rax), 10),
                Template::PixelGradient => {
                    // Top right pixel of the gradient.
                    let corner = state.cpu.memory.slice(0x8000 + 63 * 4, 4).unwrap();
                    assert_eq!(corner, [252, 0, 129, 255]);
                }
            }
        }
    }

    #[test]
    fn run_pauses_on_a_breakpoint_and_continues() {
        let mut state = counter();
        state.document.toggle_breakpoint(5);
        run_to_stop(&mut state);
        assert_eq!(state.status, ExecutionStatus::Paused);
        assert_eq!(state.document.active_exec_line, Some(5));
        assert_eq!(state.cpu.regs.get(RegId::Rax), 10);
        run_to_stop(&mut state);
        assert_eq!(state.status, ExecutionStatus::Halted);
    }

    #[test]
    fn editing_a_paused_program_keeps_the_session() {
        let mut state = IdeState::new();
        // One line: mov al, 7 ; nop ; hlt
        state.edit(|doc| doc.paste("10110000000001111001000011110100"));
        state.step();
        assert_eq!(state.cpu.regs.rip, 2);
        state.edit(|doc| doc.insert_char('1'));
        state.step();
        assert_eq!(state.status, ExecutionStatus::Error);
        state.edit(|doc| {
            doc.backspace();
            Ok(())
        });
        assert_eq!(state.status, ExecutionStatus::Paused);
        assert_eq!(state.cpu.regs.rip, 2);
        assert_eq!(state.cpu.regs.get(RegId::Rax), 7);
    }

    /// A state whose document has one editor line per instruction.
    fn program(lines: &[&[u8]]) -> IdeState {
        let mut state = IdeState::new();
        state.document = BinaryDocument::from_lines(
            lines
                .iter()
                .map(|bytes| BinaryLine::from_bytes(bytes, ""))
                .collect(),
        );
        state.edit(|_| Ok(()));
        state
    }

    /// mov al, 1 ; mov [0x1000], al ; inc al ; mov [0x1001], al ; hlt
    fn stores() -> IdeState {
        program(&[
            &[0xB0, 1],
            &[0x88, 0x04, 0x25, 0x00, 0x10, 0, 0],
            &[0xFE, 0xC0],
            &[0x88, 0x04, 0x25, 0x01, 0x10, 0, 0],
            &[0xF4],
        ])
    }

    #[test]
    fn time_travel_restores_machine_and_marker() {
        let mut state = stores();
        let observe = |state: &IdeState| {
            (
                state.cpu.regs.get(RegId::Rax),
                state.cpu.regs.rip,
                state.cpu.regs.flags,
                state.cpu.memory.slice(0x1000, 2).unwrap().to_vec(),
                state.document.active_exec_line,
            )
        };
        let mut seen = Vec::new();
        for _ in 0..3 {
            state.step();
            seen.push(observe(&state));
        }
        assert_eq!(seen[1].4, Some(2));
        assert_eq!(seen[2].4, Some(3));
        state.step_back();
        assert_eq!(observe(&state), seen[1]);
        state.step_back();
        assert_eq!(observe(&state), seen[0]);
        assert_eq!(state.cpu.instruction_count, 1);
        state.step_back();
        assert_eq!(state.document.active_exec_line, None);
        assert!(!state.can_step_back());
    }

    #[test]
    fn breakpoint_on_the_third_line_pauses_and_resumes() {
        let mut state = stores();
        state.document.toggle_breakpoint(2);
        run_to_stop(&mut state);
        assert_eq!(state.status, ExecutionStatus::Paused);
        assert_eq!(state.cpu.regs.rip, 9);
        assert_eq!(state.document.active_exec_line, Some(2));
        assert!(state
            .active_lines()
            .iter()
            .any(|line| line == "[DBG] Breakpoint hit at 0x0009 (Line 3)"));
        run_to_stop(&mut state);
        assert_eq!(state.status, ExecutionStatus::Halted);
        assert_eq!(state.cpu.memory.slice(0x1000, 2).unwrap(), [1, 2]);
    }

    #[test]
    fn memory_writes_and_stack_are_tracked() {
        // mov eax, 0x41 ; push rax ; mov [0x1000], al
        let mut state = program(&[
            &[0xB8, 0x41, 0, 0, 0],
            &[0x50],
            &[0x88, 0x04, 0x25, 0x00, 0x10, 0, 0],
        ]);
        state.step();
        assert_eq!(state.cpu.last_modified_addr, None);
        state.step();
        assert_eq!(state.cpu.last_modified_addr, Some(0xFFE8..0xFFF0));
        let rsp = state.cpu.regs.get(RegId::Rsp);
        let slots = crate::cpu::debugger::stack_slots(&state.cpu.memory, rsp);
        assert!(slots.iter().any(|s| s.offset == 0 && s.value == 0x41));
        state.step();
        assert_eq!(state.cpu.last_modified_addr, Some(0x1000..0x1001));
    }

    #[test]
    fn step_back_removes_program_output() {
        let mut state = IdeState::new();
        state.load_template(Template::HelloConsole);
        run_to_stop(&mut state);
        let printed = |state: &IdeState| state.active_lines().iter().any(|l| l == "HELLO");
        assert!(printed(&state));
        // Rewind the exit, then the two moves that set it up.
        for _ in 0..3 {
            state.step_back();
        }
        assert!(printed(&state));
        state.step_back(); // the write itself
        assert!(!printed(&state));
        assert_eq!(state.status, ExecutionStatus::Paused);
        state.step();
        assert!(printed(&state));
    }

    #[test]
    fn partial_output_lines_rewind_byte_by_byte() {
        let mut state = IdeState::new();
        for chunk in [&b"ab"[..], b"c\nd"] {
            state.cpu.output_len += chunk.len() as u64;
            state.write_stdout(chunk);
        }
        state.rewind_stdout(2);
        assert_eq!(state.active_lines().last().unwrap(), "ab");
        assert!(state.terminal.is_open());
    }

    #[test]
    fn editing_the_code_discards_history() {
        let mut state = counter();
        state.step();
        assert!(state.can_step_back());
        state.edit(|doc| doc.paste("10010000"));
        assert!(!state.can_step_back());
    }

    #[test]
    fn an_endless_loop_can_be_paused() {
        let mut state = IdeState::new();
        state.edit(|doc| doc.paste("1110101111111110")); // jmp to itself
        state.run();
        assert!(state.tick(MAX_SPEED_BATCH));
        state.pause();
        assert!(!state.tick(MAX_SPEED_BATCH));
        assert_eq!(state.status, ExecutionStatus::Paused);
    }

    #[test]
    fn empty_and_incomplete_documents_cannot_run() {
        let mut state = IdeState::new();
        state.step();
        assert_eq!(state.status, ExecutionStatus::Halted);
        state.reset();
        state.edit(|doc| doc.insert_char('1'));
        state.run();
        assert_eq!(state.status, ExecutionStatus::Error);
        state.edit(|doc| doc.paste("0000000"));
        assert_eq!(state.status, ExecutionStatus::Idle);
        assert_eq!(state.cpu.memory.bytes()[0], 0x80);
    }

    #[test]
    fn edits_keep_rip_on_the_marked_line() {
        let mut state = counter();
        state.step();
        state.edit(|doc| doc.paste("10010000"));
        assert_eq!(state.cpu.regs.rip, 3);
        assert_eq!(state.cpu.memory.bytes()[0], 0x90);
    }

    #[test]
    fn warnings_are_set_and_only_dismissed_by_their_own_timer() {
        let mut state = IdeState::new();
        state.edit(|doc| doc.insert_char('2'));
        let first = state.warning_generation;
        state.edit(|doc| doc.insert_char('x'));
        assert!(!state.dismiss_warning(first));
        assert!(state.editor_warning.is_some());
        assert!(state.dismiss_warning(state.warning_generation));
        assert_eq!(state.editor_warning, None);
        assert_eq!(state.document.lines()[0].bits(), "");
    }

    #[test]
    fn templates_keep_edits_when_cycled() {
        let mut state = IdeState::new();
        state.edit(|doc| doc.paste("10010000"));
        for _ in 0..5 {
            state.cycle_template();
        }
        assert_eq!(state.selected_template, Template::EmptyBinary);
        assert_eq!(state.document.lines()[0].bits(), "10010000");
    }

    #[test]
    fn clear_only_affects_the_active_tab() {
        let mut state = IdeState::new();
        state.clear_console();
        assert!(state.active_lines().is_empty());
        state.select_tab(PanelTab::SystemLogs);
        assert!(!state.active_lines().is_empty());
    }

    #[test]
    fn log_is_capped() {
        let mut state = counter();
        for _ in 0..MAX_LOG_LINES * 2 {
            state.run();
        }
        assert_eq!(state.active_lines().len(), MAX_LOG_LINES);
    }

    #[test]
    fn templates_assemble_to_the_expected_sizes() {
        for (template, size) in [
            (Template::EmptyBinary, 0),
            (Template::HelloConsole, 39),
            (Template::CounterLoop, 15),
            (Template::PixelGradient, 62),
            (Template::InteractiveEcho, 135),
        ] {
            let bytes = template.document().to_machine_bytes().unwrap();
            assert_eq!(bytes.len(), size, "{}", template.name());
        }
    }
}

const PROJECT_FILE: &str = "project.ra-bin-proj";
const PROJECT_BACKUP: &str = "project.backup.ra-bin-proj";

fn default_workspace() -> ProjectWorkspace {
    let mut w = ProjectWorkspace::new("R&A-PROJECT");
    // The paths are fixed and distinct, so none of these can fail.
    let _ = w.create_folder("src");
    for name in ["main.ra-bin", "helpers.ra-bin"] {
        let _ = w.create_file(&format!("src/{name}"), RaBinFile::new(name).to_bytes());
    }
    let _ = w.create_file("README.md", b"# R&A-PROJECT\n".to_vec());
    w
}

fn to_ra_bin(name: &str, document: &BinaryDocument) -> RaBinFile {
    let mut file = RaBinFile::new(name);
    for (i, line) in document.lines().iter().enumerate() {
        file.lines
            .push((i as u64, format!("{}|{}", line.bits(), line.annotation)));
        if document.has_breakpoint(i) {
            file.breakpoints.push(i as u64);
        }
    }
    file
}

fn to_document(file: &RaBinFile) -> Result<BinaryDocument, FormatError> {
    let lines = file
        .lines
        .iter()
        .map(|(_, text)| {
            let (bits, note) = text.split_once('|').unwrap_or((text.as_str(), ""));
            BinaryLine::from_bits(bits, note).map_err(|_| FormatError::Corrupt)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if lines
        .iter()
        .try_fold(0usize, |total, line| total.checked_add(line.bits().len()))
        .is_none_or(|size| size > crate::editor::document::MAX_DOCUMENT_BITS)
    {
        return Err(FormatError::Corrupt);
    }
    let mut document = BinaryDocument::from_lines(lines);
    for &line in &file.breakpoints {
        if (line as usize) < document.lines().len() {
            document.toggle_breakpoint(line as usize);
        }
    }
    Ok(document)
}

impl IdeState {
    fn swap_document(&mut self, document: BinaryDocument) -> BinaryDocument {
        let old = std::mem::replace(&mut self.document, document);
        self.editor_warning = None;
        self.reset_machine();
        old
    }

    /// Writes the editor buffer into the open `.ra-bin` node.
    fn sync_workspace(&mut self) -> Result<(), FormatError> {
        let Some(path) = self.workspace.active.clone() else {
            return Ok(());
        };
        let name = path.rsplit('/').next().unwrap_or(&path);
        let bytes = to_ra_bin(name, &self.document).to_bytes();
        self.workspace.write(&path, bytes)
    }

    fn show_template_buffer(&mut self) {
        let template = self.selected_template;
        let document = self
            .saved_documents
            .remove(&template)
            .unwrap_or_else(|| template.document());
        self.swap_document(document);
    }

    fn leave_workspace_file(&mut self) {
        match self.sync_workspace() {
            Ok(()) => {
                self.workspace.active = None;
                self.show_template_buffer();
            }
            Err(error) => self.project_log("close", Err(error)),
        }
    }

    fn project_log(&mut self, action: &str, result: Result<(), FormatError>) {
        match result {
            Ok(()) => self.print(format!("project: {action} ok")),
            Err(error) => self.print(format!("project: {action} failed: {error:?}")),
        }
    }

    fn load_node(&mut self, path: &str) -> Result<(), FormatError> {
        let file = RaBinFile::from_bytes(self.workspace.read(path)?)?;
        let document = to_document(&file)?;
        let was_template = self.workspace.active.is_none();
        self.workspace.open_file(path)?;
        let old = self.swap_document(document);
        if was_template {
            self.saved_documents.insert(self.selected_template, old);
        }
        Ok(())
    }

    /// Only `.ra-bin` files open in the binary editor.
    pub fn open_workspace_node(&mut self, path: &str) {
        if !path.ends_with(".ra-bin") || self.workspace.active.as_deref() == Some(path) {
            return;
        }
        let result = self.sync_workspace().and_then(|()| self.load_node(path));
        self.project_log("open file", result);
    }

    pub fn new_ra_bin_file(&mut self, name: &str) {
        let short = name.rsplit('/').next().unwrap_or(name);
        let result = self
            .workspace
            .create_file(name, RaBinFile::new(short).to_bytes());
        let ok = result.is_ok();
        self.project_log("new file", result);
        if ok {
            self.open_workspace_node(name);
        }
    }

    /// The first unused root name of the form `{stem}{n}{suffix}`.
    fn free_name(&self, stem: &str, suffix: &str) -> String {
        let mut n = 1;
        loop {
            let name = format!("{stem}{n}{suffix}");
            if !self.workspace.nodes.contains_key(&name) {
                return name;
            }
            n += 1;
        }
    }

    fn reveal_explorer(&mut self) {
        self.side_drawer = SideDrawer::None;
        self.explorer_open = true;
    }

    pub fn new_untitled_file(&mut self) {
        self.reveal_explorer();
        let name = self.free_name("file", ".ra-bin");
        self.new_ra_bin_file(&name);
    }

    pub fn new_untitled_folder(&mut self) {
        self.reveal_explorer();
        let name = self.free_name("folder", "");
        self.create_workspace_folder(&name);
    }

    /// Every `.ra-bin` in a canonical encoding, with the open file taken from
    /// the editor, so that merely opening a file is not a change.
    fn current_ra_bins(&self) -> BTreeMap<String, Vec<u8>> {
        self.workspace
            .nodes
            .iter()
            .filter(|(path, _)| path.ends_with(".ra-bin"))
            .filter_map(|(path, _)| {
                let bytes = self.workspace.read(path).ok()?;
                let name = path.rsplit('/').next().unwrap_or(path);
                let canonical = if self.workspace.active.as_deref() == Some(path.as_str()) {
                    to_ra_bin(name, &self.document).to_bytes()
                } else {
                    RaBinFile::from_bytes(bytes)
                        .and_then(|file| to_document(&file))
                        .map_or_else(
                            |_| bytes.to_vec(),
                            |document| to_ra_bin(name, &document).to_bytes(),
                        )
                };
                Some((path.clone(), canonical))
            })
            .collect()
    }

    /// The `.ra-bin` files that differ from the last snapshot, by path.
    pub fn changed_ra_bins(&self) -> Vec<(ChangeKind, String)> {
        let current = self.current_ra_bins();
        let mut changes: Vec<(ChangeKind, String)> = current
            .iter()
            .filter_map(|(path, bytes)| match self.snapshot.get(path) {
                None => Some((ChangeKind::Added, path.clone())),
                Some(old) if old != bytes => Some((ChangeKind::Modified, path.clone())),
                Some(_) => None,
            })
            .collect();
        changes.extend(
            self.snapshot
                .keys()
                .filter(|path| !current.contains_key(*path))
                .map(|path| (ChangeKind::Deleted, path.clone())),
        );
        changes.sort_by(|a, b| a.1.cmp(&b.1));
        changes
    }

    /// Records an in-memory snapshot. This is not a Git commit.
    pub fn commit_snapshot(&mut self) {
        let count = self.changed_ra_bins().len();
        if count == 0 {
            self.announce("nothing to commit".into());
            return;
        }
        self.snapshot = self.current_ra_bins();
        self.snapshot_count += 1;
        self.announce(format!(
            "local snapshot #{}: {count} file(s)",
            self.snapshot_count
        ));
    }

    pub fn create_workspace_folder(&mut self, name: &str) {
        let result = self.workspace.create_folder(name);
        self.project_log("new folder", result);
    }

    pub fn delete_workspace_node(&mut self, path: &str) {
        let was_open = self.workspace.active.is_some();
        let result = self.workspace.delete(path);
        if was_open && self.workspace.active.is_none() {
            self.show_template_buffer();
        }
        self.project_log("delete", result);
    }

    fn write_project(&mut self, file: &str) -> Result<(), FormatError> {
        self.sync_workspace()?;
        let path = self.export_path(file);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| FormatError::Io(e.to_string()))?;
        }
        self.workspace.save(&path, &self.project_password)
    }

    pub fn save_encrypted_project_to_disk(&mut self) {
        if self.project_password == DEFAULT_KEY {
            self.print("Security notice: this legacy project key is public; it provides no password confidentiality.");
        }
        let result = self.write_project(PROJECT_FILE);
        self.project_log("save encrypted project", result);
    }

    /// The project in memory is backed up before it is replaced.
    pub fn load_encrypted_project_from_disk(&mut self) {
        let path = self.export_path(PROJECT_FILE);
        let result = ProjectWorkspace::load(&path, &self.project_password).and_then(|loaded| {
            self.write_project(PROJECT_BACKUP)?;
            if self.workspace.active.take().is_some() {
                self.show_template_buffer();
            }
            self.workspace = loaded;
            match self.workspace.active.take() {
                Some(active) => self.load_node(&active),
                None => Ok(()),
            }
        });
        // A different project starts with its own, clean history.
        if result.is_ok() {
            self.snapshot = self.current_ra_bins();
            self.snapshot_count = 0;
        }
        self.project_log("open encrypted project", result);
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;

    #[test]
    fn files_keep_their_own_code_and_survive_reload() {
        let mut s = IdeState::new();
        s.export_dir = std::env::temp_dir().join(format!("ra-bin-{}", std::process::id()));
        let line =
            |bits| BinaryDocument::from_lines(vec![BinaryLine::from_bits(bits, "n").unwrap()]);

        s.open_workspace_node("src/main.ra-bin");
        s.document = line("10010000");
        s.document.toggle_breakpoint(0);
        s.new_ra_bin_file("src/other.ra-bin");
        s.document = line("11000011");
        s.open_workspace_node("src/main.ra-bin");
        assert_eq!(s.document.lines()[0].bits(), "10010000");
        assert!(s.document.has_breakpoint(0));

        s.save_encrypted_project_to_disk();
        s.delete_workspace_node("src");
        assert!(s.workspace.active.is_none());
        s.load_encrypted_project_from_disk();
        assert_eq!(s.document.lines()[0].bits(), "10010000");
        s.open_workspace_node("src/other.ra-bin");
        assert_eq!(s.document.lines()[0].bits(), "11000011");
        assert!(!s.document.has_breakpoint(0));
        let _ = std::fs::remove_dir_all(&s.export_dir);
    }
}

#[cfg(test)]
mod stage9c_tests {
    use super::*;

    const MAIN: &str = "src/main.ra-bin";

    fn code(bits: &str) -> BinaryDocument {
        BinaryDocument::from_lines(vec![BinaryLine::from_bits(bits, "note").unwrap()])
    }

    fn in_temp_dir(name: &str) -> IdeState {
        let mut s = IdeState::new();
        s.export_dir = std::env::temp_dir().join(format!("ra-9c-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&s.export_dir);
        s
    }

    #[test]
    fn ra_bin_disk_round_trip_keeps_lines_and_breakpoints() {
        let mut s = in_temp_dir("roundtrip");
        s.document = code("10010000");
        s.document.toggle_breakpoint(0);
        s.save_ra_bin_to_disk();
        s.document = code("11000011");
        s.load_ra_bin_from_disk();
        assert_eq!(s.document.lines()[0].bits(), "10010000");
        assert_eq!(s.document.lines()[0].annotation, "note");
        assert!(s.document.has_breakpoint(0));
        let _ = std::fs::remove_dir_all(&s.export_dir);
    }

    #[test]
    fn loading_ra_bin_does_not_clobber_the_open_workspace_file() {
        let mut s = in_temp_dir("clobber");
        s.document = code("10010000");
        s.save_ra_bin_to_disk();
        s.open_workspace_node(MAIN);
        s.document = code("11000011");
        s.load_ra_bin_from_disk();
        assert!(s.workspace.active.is_none());
        assert_eq!(s.document.lines()[0].bits(), "10010000");
        s.open_workspace_node(MAIN);
        assert_eq!(s.document.lines()[0].bits(), "11000011");
        let _ = std::fs::remove_dir_all(&s.export_dir);
    }

    #[test]
    fn a_missing_ra_bin_leaves_the_buffer_alone() {
        let mut s = in_temp_dir("missing");
        s.open_workspace_node(MAIN);
        s.document = code("11000011");
        s.load_ra_bin_from_disk();
        assert_eq!(s.workspace.active.as_deref(), Some(MAIN));
        assert_eq!(s.document.lines()[0].bits(), "11000011");
    }

    #[test]
    fn menus_drawers_and_modal_toggle() {
        let mut s = IdeState::new();
        s.toggle_file_menu();
        assert!(s.file_menu_open);
        s.open_account();
        assert!(!s.file_menu_open && s.settings_open);
        assert_eq!(s.settings_tab, SettingsTab::Account);
        s.select_settings_tab(SettingsTab::DangerZone);
        assert_eq!(s.settings_tab, SettingsTab::DangerZone);
        s.close_settings();
        s.toggle_settings();
        assert_eq!(s.settings_tab, SettingsTab::Settings);
        s.toggle_side_drawer(SideDrawer::GitHub);
        s.toggle_side_drawer(SideDrawer::Extensions);
        assert_eq!(s.side_drawer, SideDrawer::Extensions);
        s.toggle_explorer();
        assert!(s.side_drawer == SideDrawer::None && s.explorer_open);
        s.toggle_activity_bar();
        assert!(s.activity_bar_expanded);
    }

    #[test]
    fn escape_closes_layers_top_down() {
        let mut s = IdeState::new();
        s.side_drawer = SideDrawer::GitHub;
        s.vram_window_open = true;
        s.snippets_open = true;
        s.console_expanded = true;
        s.settings_open = true;
        s.file_menu_open = true;
        let open = |s: &IdeState| {
            [
                s.file_menu_open,
                s.settings_open,
                s.console_expanded,
                s.snippets_open,
                s.vram_window_open,
                s.side_drawer != SideDrawer::None,
            ]
        };
        for closed in 1..=6 {
            s.escape();
            assert_eq!(open(&s), std::array::from_fn(|i| i >= closed));
        }
    }

    #[test]
    fn snapshots_track_added_modified_and_deleted_files() {
        let mut s = IdeState::new();
        assert!(s.changed_ra_bins().is_empty());
        s.open_workspace_node(MAIN);
        s.open_workspace_node("src/helpers.ra-bin");
        assert!(s.changed_ra_bins().is_empty(), "opening is not a change");
        s.commit_snapshot();
        assert_eq!(s.snapshot_count, 0);

        s.document = code("10010000");
        s.new_untitled_file();
        s.delete_workspace_node(MAIN);
        assert_eq!(
            s.changed_ra_bins(),
            vec![
                (ChangeKind::Added, "file1.ra-bin".to_string()),
                (ChangeKind::Modified, "src/helpers.ra-bin".to_string()),
                (ChangeKind::Deleted, MAIN.to_string()),
            ]
        );
        s.commit_snapshot();
        assert_eq!(s.snapshot_count, 1);
        assert!(s.changed_ra_bins().is_empty());
    }
}

#[cfg(test)]
mod stage10_tests {
    use super::*;
    #[test]
    fn shortcut_presets_cycle_without_collisions() {
        let mut map = ShortcutMap::default();
        for action in ShortcutAction::ALL {
            for preset in action.presets() {
                assert_eq!(map.key(action), preset);
                assert_eq!(map.action(preset), Some(action));
                map.cycle(action);
            }
        }
        assert_eq!(map, ShortcutMap::default());
    }

    #[test]
    fn shortcut_dispatch_controls_vm_and_python_preview() {
        let mut s = IdeState::new();
        s.load_template(Template::CounterLoop);
        s.execute_shortcut(ShortcutAction::Step);
        assert!(s.can_step_back());
        s.execute_shortcut(ShortcutAction::Back);
        assert!(!s.can_step_back());
        s.execute_shortcut(ShortcutAction::Translator);
        assert!(s.python_translator_open);
        s.execute_shortcut(ShortcutAction::Translator);
        assert!(!s.python_translator_open);
    }

    #[test]
    fn shortcut_settings_round_trip_and_reset() {
        let mut s = IdeState::new();
        let dir = s.export_dir.clone();
        s.set_language(Language::Hebrew);
        s.set_theme(ThemeMode::FrostedIceLight);
        assert!(s.glass_enabled);
        s.toggle_glass();
        s.set_default_speed(50);
        s.cycle_shortcut(ShortcutAction::Run);
        assert_eq!(s.shortcuts.key(ShortcutAction::Run), "F6");
        s = IdeState::with_export_dir(dir.clone());
        assert_eq!(s.language, Language::Hebrew);
        assert_eq!(s.theme_mode, ThemeMode::FrostedIceLight);
        assert!(!s.glass_enabled);
        assert_eq!(s.execution_speed_ms, 50);
        assert_eq!(s.shortcuts.action("F6"), Some(ShortcutAction::Run));
        s.demo_sign_in(AuthProvider::Google);
        s.factory_reset();
        assert!(s.account.connected_user.is_some());
        s.factory_reset();
        assert!(s.account.connected_user.is_none());
        assert_eq!(s.shortcuts, ShortcutMap::default());
        assert_eq!(s.language, Language::English);
        assert!(!dir.join("settings.cfg").exists());
        assert!(!dir.join("account.session").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn translator_toggle_and_ai_preferences_survive_restart_and_reset() {
        let mut state = IdeState::new();
        let dir = state.export_dir.clone();
        assert!(!state.python_translator_open);
        state.toggle_python_translator();
        assert!(state.python_translator_open);
        state.set_ai_provider(AiProvider::OllamaLocal);
        state.ai_config.ollama_model = "llama3.2".into();
        state.save_ai_config();
        let mut restored = IdeState::with_export_dir(dir.clone());
        assert_eq!(restored.ai_config.provider, AiProvider::OllamaLocal);
        assert_eq!(restored.ai_config.ollama_model, "llama3.2");
        restored.factory_reset();
        assert!(dir.join("ai_config.cfg").exists());
        restored.factory_reset();
        assert!(!dir.join("ai_config.cfg").exists());
        assert_eq!(restored.ai_config.provider, AiProvider::GoogleAiStudio);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn danger_confirmation_and_uninstaller_resolution() {
        let mut s = IdeState::new();
        let dir = s.export_dir.clone();
        let exe = dir.join("bin/ide.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        assert!(!s.confirm_danger(DangerAction::Uninstall));
        assert!(s.confirm_danger(DangerAction::Uninstall));
        assert!(!s.confirm_danger(DangerAction::Reset));
        assert!(!s.confirm_danger(DangerAction::Uninstall));
        assert!(resolve_uninstaller(&exe, &dir).is_none());
        std::fs::write(dir.join("uninstall.exe"), []).unwrap();
        assert_eq!(
            resolve_uninstaller(&exe, &dir),
            Some(dir.join("uninstall.exe"))
        );
        let adjacent = exe.parent().unwrap().join("uninstall.exe");
        std::fs::write(&adjacent, []).unwrap();
        assert_eq!(resolve_uninstaller(&exe, &dir), Some(adjacent));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
