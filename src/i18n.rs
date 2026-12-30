//! Interface languages and text direction. Independent of GPUI.
//!
//! Only the interface is translated. Bits, addresses, registers, disassembly
//! and terminal output are never translated or mirrored.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Hebrew,
    Spanish,
}

impl Language {
    #[allow(dead_code)] // the tests iterate it
    pub const ALL: [Language; 3] = [Self::English, Self::Hebrew, Self::Spanish];

    pub fn direction(self) -> Direction {
        match self {
            Self::Hebrew => Direction::Rtl,
            Self::English | Self::Spanish => Direction::Ltr,
        }
    }

    pub fn is_rtl(self) -> bool {
        self.direction() == Direction::Rtl
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English (LTR)",
            Self::Hebrew => "עברית (RTL)",
            Self::Spanish => "Español (LTR)",
        }
    }

    pub fn display_label(self) -> &'static str {
        if self.is_rtl() && cfg!(windows) {
            static LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            LABEL.get_or_init(|| visual_rtl(self.label())).as_str()
        } else { self.label() }
    }

    /// English -> Hebrew -> Spanish -> English.
    pub fn next(self) -> Self {
        match self {
            Self::English => Self::Hebrew,
            Self::Hebrew => Self::Spanish,
            Self::Spanish => Self::English,
        }
    }
}

macro_rules! texts {
    ($($key:ident => $en:expr, $he:expr, $es:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum TextKey { $($key,)* }

        impl TextKey {
            #[allow(dead_code)] // the tests iterate it
            pub const ALL: &'static [TextKey] = &[$(TextKey::$key,)*];
        }

        pub fn text(language: Language, key: TextKey) -> &'static str {
            match key {
                $(TextKey::$key => match language {
                    Language::English => $en,
                    Language::Hebrew => $he,
                    Language::Spanish => $es,
                },)*
            }
        }
    };
}

/// DirectWrite in GPUI 0.2.2 shapes these interface strings in LTR order.
/// Apply Unicode bidi ordering once, retaining the logical originals for
/// accessibility, native menus, tests and other non-rendering consumers.
pub fn display_text(language: Language, key: TextKey) -> &'static str {
    if !language.is_rtl() || !cfg!(windows) { return text(language, key); }
    static VISUAL: std::sync::OnceLock<std::collections::HashMap<TextKey, String>> = std::sync::OnceLock::new();
    VISUAL.get_or_init(|| TextKey::ALL.iter().map(|&key| (key, visual_rtl(text(Language::Hebrew, key)))).collect())
        .get(&key).map(String::as_str).unwrap_or_else(|| text(language, key))
}

pub fn visual_rtl(value: &str) -> String {
    let bidi = unicode_bidi::BidiInfo::new(value, Some(unicode_bidi::Level::rtl()));
    let mut output = String::new();
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            if levels[run.start].is_rtl() {
                output.extend(value[run].chars().rev().map(|c| match c {
                    '(' => ')', ')' => '(', '[' => ']', ']' => '[',
                    '{' => '}', '}' => '{', '<' => '>', '>' => '<', _ => c,
                }));
            } else {
                output.push_str(&value[run]);
            }
        }
    }
    output.chars().filter(|c| !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect()
}

// Hebrew strings that mix in Latin text or punctuation are wrapped in an
// RTL embedding (U+202B .. U+202C) so they order correctly.
texts! {
    Explorer => "Explorer", "סייר", "Explorador";
    Debugger => "Debugger", "מנפה שגיאות", "Depurador";
    NewRaBinFile => "New file", "קובץ חדש", "Nuevo archivo";
    NewFolder => "New folder", "תיקייה חדשה", "Nueva carpeta";
    SaveEncryptedProject => "Save project", "שמירת פרויקט", "Guardar proyecto";
    OpenEncryptedProject => "Open project", "פתיחת פרויקט", "Abrir proyecto";
    Run => "Run", "הרצה", "Ejecutar";
    Pause => "Pause", "השהה", "Pausar";
    StepForward => "Step", "צעד קדימה", "Avanzar";
    StepBack => "Back", "צעד אחורה", "Retroceder";
    Reset => "Reset", "איפוס", "Reiniciar";
    Templates => "Template", "תבניות", "Plantilla";
    InjectBlock => "+ Snippet", "הזרקת בלוק", "Insertar bloque";
    ExportBin => "Export .BIN", "\u{202B}ייצוא \u{200E}.BIN\u{202C}", "Exportar .BIN";
    BuildReleaseSuite => "Build Release Suite (3 EXEs)", "בניית חבילת הפצה (3 EXEs)", "Compilar distribución (3 EXE)";
    ReleaseBuilding => "Building release suite…", "בונה חבילת הפצה…", "Compilando distribución…";
    ReleaseBuilt => "Release suite ready", "חבילת ההפצה מוכנה", "Distribución lista";
    BuildExe => "Build .EXE", "\u{202B}בניית \u{200E}.EXE\u{202C}", "Crear .EXE";
    Save => "Save", "שמירה", "Guardar";
    Load => "Load", "טעינה", "Cargar";
    Files => "Files", "קבצים", "Archivos";

    TipRun => "Run (F5 toggles Run / Pause)", "\u{202B}הרצה (F5 מחליף בין הרצה להשהיה)\u{202C}", "Ejecutar (F5 alterna ejecutar / pausar)";
    TipPause => "Pause (F5)", "\u{202B}השהה (F5)\u{202C}", "Pausar (F5)";
    TipStep => "Step one instruction (F10)", "\u{202B}הוראה אחת קדימה (F10)\u{202C}", "Avanzar una instrucción (F10)";
    TipStepBack => "Step back one instruction (Shift+F10)", "\u{202B}הוראה אחת אחורה (Shift+F10)\u{202C}", "Retroceder una instrucción (Shift+F10)";
    TipReset => "Reset the VM (Ctrl+R / Cmd+R)", "\u{202B}איפוס המכונה (Ctrl+R / Cmd+R)\u{202C}", "Reiniciar la VM (Ctrl+R / Cmd+R)";
    TipSnippets => "Binary Snippets Library (Esc closes)", "\u{202B}ספריית בלוקים בינאריים (Esc לסגירה)\u{202C}", "Biblioteca de bloques (Esc cierra)";
    TipSave => "Save the open buffer to workspace.bs64", "\u{202B}שמירת החוצץ הפתוח אל workspace.bs64\u{202C}", "Guardar el búfer en workspace.bs64";
    TipLoad => "Load workspace.bs64 (the open buffer is backed up)", "\u{202B}טעינת workspace.bs64 (החוצץ הפתוח מגובה)\u{202C}", "Cargar workspace.bs64 (se respalda el búfer)";
    TipExportBin => "Write the raw machine code to program.bin", "\u{202B}כתיבת קוד המכונה אל program.bin\u{202C}", "Escribir el código máquina en program.bin";
    TipBuildExe => "Build a Windows x64 console program, program.exe", "\u{202B}בניית תוכנית מסוף ל-Windows x64 בשם program.exe\u{202C}", "Crear program.exe (consola de Windows x64)";

    StatusReady => "Ready", "מוכן", "Listo";
    StatusRunning => "Running", "רץ", "En ejecución";
    StatusPaused => "Paused", "מושהה", "En pausa";
    StatusHalted => "Halted", "הסתיים", "Detenido";
    StatusWaiting => "Waiting for input", "ממתין לקלט", "Esperando entrada";
    StatusError => "Error", "שגיאה", "Error";

    Registers => "64-bit CPU Registers", "רגיסטרים 64-ביט", "Registros de 64 bits";
    CpuFlags => "CPU Flags", "דגלי מעבד", "Indicadores de CPU";
    RamMap => "RAM Map", "\u{202B}מפת זיכרון RAM\u{202C}", "Mapa de memoria RAM";
    Stack => "Stack", "מחסנית", "Pila";
    Code => "Code", "קוד", "Código";
    Data => "Data", "נתונים", "Datos";
    Step => "Step", "צעד", "Paso";

    TerminalOutput => "Console", "פלט טרמינל", "Terminal";
    SystemLog => "System Logs", "יומן מערכת", "Registro del sistema";
    VramView => "VRAM Display", "\u{202B}תצוגה גרפית VRAM\u{202C}", "Pantalla VRAM";
    Clear => "Clear", "נקה", "Limpiar";
    Dock => "Dock", "עגינה", "Acoplar";
    PopOut => "Pop Out", "חלון צף", "Desacoplar";
    GpuScreen => "GPU Screen", "\u{202B}מסך GPU\u{202C}", "Pantalla GPU";
    LiveTerminal => "Binary CMD 64: Live Terminal", "מסוף חי", "CMD binario 64: terminal en vivo";
    Close => "Close", "סגירה", "Cerrar";
    StdinBanner => "Program is waiting for keyboard input. Type below and press Enter.", "\u{202B}התוכנית ממתינה לקלט. הקלידו למטה ולחצו Enter.\u{202C}", "El programa espera entrada. Escriba abajo y pulse Intro.";

    Binary => "Binary", "בינארי", "Binario";
    Disassembly => "Live Disassembly", "פירוק חי", "Desensamblado";
    Address => "Addr / Line", "כתובת / שורה", "Dir. / línea";
    RawBinary => "64-bit Raw Binary", "בינארי גולמי 64-ביט", "Binario puro de 64 bits";
    Line => "Line", "שורה", "Línea";
    Bit => "Bit", "ביט", "Bit";
    TotalBytes => "Total Bytes", "סך הבתים", "Bytes totales";
    Valid => "Valid", "תקינות", "Válidas";
    Incomplete => "Incomplete", "חלקיות", "Incompletas";
    MissingBits => "Missing bits", "ביטים חסרים", "Faltan bits";

    VirtualGpu => "Virtual GPU Display", "\u{202B}תצוגת GPU וירטואלי\u{202C}", "Pantalla de GPU virtual";
    Float => "Float", "ציפה", "Flotar";
    ClearVram => "Clear VRAM", "\u{202B}ניקוי VRAM\u{202C}", "Borrar VRAM";
    Colors256 => "256-Color", "256 צבעים", "256 colores";
    Writes => "writes", "כתיבות", "escrituras";
    PixelHint => "Hover or click a pixel", "רחפו או לחצו על פיקסל", "Apunte o pulse un píxel";

    Snippets => "Binary Snippets", "בלוקים בינאריים", "Bloques binarios";
    Bytes => "bytes", "בתים", "bytes";
    CategoryIo => "I/O", "קלט/פלט", "E/S";
    CategoryFlow => "Control flow", "בקרת זרימה", "Flujo de control";
    CategoryGraphics => "Graphics", "גרפיקה", "Gráficos";
    CategoryProcess => "Process", "תהליך", "Proceso";
    SnippetPrint => "Print String (sys_write)", "\u{202B}הדפסת מחרוזת (sys_write)\u{202C}", "Imprimir texto (sys_write)";
    SnippetRead => "Read Stdin Input (sys_read)", "\u{202B}קריאת קלט (sys_read)\u{202C}", "Leer entrada (sys_read)";
    SnippetCountdown => "Countdown Loop (RCX)", "\u{202B}לולאת ספירה לאחור (RCX)\u{202C}", "Bucle de cuenta atrás (RCX)";
    SnippetPixel => "Plot VRAM Pixel (INT 0x10)", "\u{202B}ציור פיקסל ב-VRAM (INT 0x10)\u{202C}", "Dibujar píxel en VRAM (INT 0x10)";
    SnippetCall => "Function Call & Return", "קריאה לפונקציה וחזרה", "Llamada y retorno de función";
    SnippetExit => "Clean Exit (sys_exit)", "\u{202B}יציאה מסודרת (sys_exit)\u{202C}", "Salida limpia (sys_exit)";
    DescPrint => "Writes HI to stdout. The text sits inline and is jumped over.", "\u{202B}כותב HI לפלט. הטקסט משובץ בקוד ומדלגים מעליו.\u{202C}", "Escribe HI en la salida. El texto va en línea y se salta.";
    DescRead => "Reads up to 64 keyboard bytes into RAM at 0x2000.", "\u{202B}קורא עד 64 בתים מהמקלדת אל הכתובת 0x2000.\u{202C}", "Lee hasta 64 bytes del teclado en 0x2000.";
    DescCountdown => "RCX counts from 10 down to 0 with DEC and JNZ.", "\u{202B}RCX סופר מ-10 עד 0 בעזרת DEC ו-JNZ.\u{202C}", "RCX cuenta de 10 a 0 con DEC y JNZ.";
    DescPixel => "Plots one pixel at CX=32, DX=32.", "\u{202B}מצייר פיקסל אחד בנקודה CX=32, DX=32.\u{202C}", "Dibuja un píxel en CX=32, DX=32.";
    DescCall => "Calls a function with an RBP frame, then skips its body.", "\u{202B}קורא לפונקציה עם מסגרת RBP ואז מדלג על גופה.\u{202C}", "Llama a una función con marco RBP y salta su cuerpo.";
    DescExit => "Ends the program with exit code 0.", "מסיים את התוכנית עם קוד יציאה 0", "Termina el programa con código 0.";
    TemplateEmpty => "Empty Binary", "בינארי ריק", "Binario vacío";
    TemplateHello => "Hello Console", "שלום מסוף", "Hola consola";
    TemplateCounter => "Counter Loop", "לולאת מונה", "Bucle contador";
    TemplateGradient => "Pixel Gradient", "מעבר צבעים", "Degradado";
    TemplateEcho => "Interactive Echo", "הד אינטראקטיבי", "Eco interactivo";

    FileMenu => "File ▾", "קובץ ▾", "Archivo ▾";
    MenuNewFile => "New File (.ra-bin)", "\u{202B}קובץ חדש (.ra-bin)\u{202C}", "Nuevo archivo (.ra-bin)";
    SaveRaBin => "Save .ra-bin", "\u{202B}שמירת .ra-bin\u{202C}", "Guardar .ra-bin";
    LoadRaBin => "Load .ra-bin", "\u{202B}טעינת .ra-bin\u{202C}", "Cargar .ra-bin";
    MenuSaveProject => "Save Encrypted Project (.ra-bin-proj)", "\u{202B}שמירת פרויקט מוצפן (.ra-bin-proj)\u{202C}", "Guardar proyecto cifrado (.ra-bin-proj)";
    MenuOpenProject => "Open Encrypted Project (.ra-bin-proj)", "\u{202B}פתיחת פרויקט מוצפן (.ra-bin-proj)\u{202C}", "Abrir proyecto cifrado (.ra-bin-proj)";
    Account => "Account", "חשבון", "Cuenta";
    Settings => "Settings", "הגדרות", "Ajustes";
    DangerZone => "Danger Zone", "אזור מסוכן", "Zona de peligro";
    CloseEsc => "Close (Esc)", "\u{202B}סגירה (Esc)\u{202C}", "Cerrar (Esc)";
    SignGoogle => "Sign in with Google", "התחברות עם Google", "Iniciar sesión con Google";
    SignGitHub => "Sign in with GitHub", "התחברות עם GitHub", "Iniciar sesión con GitHub";
    QuickDemo => "Quick Local Sign-In (Demo Profile)", "התחברות מקומית מהירה (פרופיל הדגמה)", "Acceso local rápido (perfil de demostración)";
    SignOut => "Sign Out", "התנתקות", "Cerrar sesión";
    NotConnected => "Not connected", "לא מחובר", "Sin conexión";
    ConnectedAs => "Connected as", "מחובר בתור", "Conectado como";
    DemoProfile => "Demo profile", "פרופיל הדגמה", "Perfil de demostración";
    OAuthFailed => "Sign-in failed. See System Logs.", "ההתחברות נכשלה. ראו יומן מערכת.", "Error de sesión. Consulte el registro.";
    OAuthPending => "Waiting for browser sign-in…", "ממתין להתחברות בדפדפן…", "Esperando acceso en el navegador…";
    OAuthConfig => "Configure the provider client ID and secret if required. See System Logs.", "הגדירו מזהה לקוח וסוד לפי הצורך. ראו יומן מערכת.", "Configure el ID y secreto de cliente si se requiere. Consulte el registro.";
    Appearance => "Appearance", "מראה", "Apariencia";
    LanguageLayout => "Language & layout direction", "שפה וכיוון פריסה", "Idioma y dirección del diseño";
    KeyboardShortcuts => "Keyboard Shortcuts", "קיצורי מקלדת", "Atajos de teclado";
    CyclePreset => "Cycle Preset", "החלפת קיצור", "Cambiar preajuste";
    ResetDefaults => "Reset Defaults", "שחזור ברירת מחדל", "Restaurar valores";
    RunPause => "Run / Pause", "הרצה / השהיה", "Ejecutar / Pausar";
    ToggleBreakpoint => "Toggle Breakpoint", "החלפת נקודת עצירה", "Alternar punto de interrupción";
    ToggleTranslator => "Toggle Python Translator", "הצגת מתרגם Python", "Alternar traductor Python";
    ExecutionEncryption => "Execution & Project Encryption", "הרצה והצפנת פרויקט", "Ejecución y cifrado de proyecto";
    DefaultSpeed => "Default execution speed", "מהירות הרצה ברירת מחדל", "Velocidad de ejecución predeterminada";
    Cipher => "Active project cipher", "צופן הפרויקט הפעיל", "Cifrado activo del proyecto";
    FactoryReset => "Clear Workspace & Reset All Settings", "ניקוי סביבת עבודה ואיפוס הגדרות", "Limpiar espacio y restablecer ajustes";
    FactoryNote => "Clears the open workspace, cached templates, local account and preferences.", "מנקה את סביבת העבודה, התבניות, החשבון וההעדפות המקומיות.", "Borra el espacio abierto, plantillas en caché, cuenta y preferencias locales.";
    ConfirmReset => "Are you sure? Click again to reset.", "האם אתם בטוחים? לחצו שוב לאיפוס.", "¿Seguro? Pulse de nuevo para restablecer.";
    Uninstall => "Uninstall R&A Binary IDE", "הסרת R&A Binary IDE", "Desinstalar R&A Binary IDE";
    UninstallNote => "Launch the full system uninstaller and close the IDE.", "הפעלת מסיר ההתקנה וסגירת סביבת הפיתוח.", "Iniciar el desinstalador del sistema y cerrar el IDE.";
    ConfirmUninstall => "Are you sure? Click again to run uninstall.exe", "האם אתם בטוחים? לחצו שוב להפעלת uninstall.exe", "¿Seguro? Pulse de nuevo para ejecutar uninstall.exe";
    UninstallerMissing => "uninstall.exe is unavailable. Use the complete R&A release suite.", "uninstall.exe אינו זמין. השתמשו בחבילת ההפצה המלאה.", "uninstall.exe no está disponible. Use la distribución completa.";
    SetupTitle => "R&A Binary IDE — 64-Bit Native Setup", "התקנת R&A Binary IDE — 64 סיביות", "R&A Binary IDE — instalación nativa de 64 bits";
    Welcome => "Welcome", "ברוכים הבאים", "Bienvenida";
    WhyIde => "Why R&A Binary IDE?", "למה R&A Binary IDE?", "¿Por qué R&A Binary IDE?";
    TermsLicense => "Terms & License", "תנאים ורישיון", "Términos y licencia";
    InstallPage => "Install", "התקנה", "Instalar";
    SetupWelcomeNote => "Install the native x86-64 workspace, debugger, virtual GPU and Python AI assistant.", "התקנת סביבת x86-64, מנפה שגיאות, GPU וירטואלי ועוזר Python AI.", "Instala el espacio x86-64, depurador, GPU virtual y asistente Python con IA.";
    NextPage => "Next", "הבא", "Siguiente";
    PreviousPage => "Back", "חזרה", "Atrás";
    AcceptTerms => "I accept the R&A Terms & License Agreement", "אני מסכים לתנאי השימוש והרישיון של R&A", "Acepto los términos y la licencia de R&A";
    InstallDirectory => "Installation directory", "תיקיית התקנה", "Directorio de instalación";
    InstallReady => "Ready to install", "מוכן להתקנה", "Listo para instalar";
    Installing => "Installing…", "מתקין…", "Instalando…";
    InstallComplete => "Installation complete", "ההתקנה הושלמה", "Instalación completa";
    LaunchIde => "Launch R&A Binary IDE", "הפעלת R&A Binary IDE", "Abrir R&A Binary IDE";
    InstallFailed => "Installation failed", "ההתקנה נכשלה", "Error de instalación";
    BenchmarkNote => "Illustrative comparison values supplied for this release; not measured benchmarks.", "ערכי השוואה להמחשה שסופקו לגרסה זו; אינם תוצאות מדידה.", "Valores comparativos ilustrativos para esta versión; no son mediciones.";
    Metric => "Metric", "מדד", "Métrica";
    NativeIde => "R&A (Rust + GPUI)", "סביבת R&A (Rust + GPUI)", "R&A (Rust + GPUI)";
    WebIde => "Standard Electron/Web IDE", "סביבת Electron/Web רגילה", "IDE Electron/Web estándar";
    IdleRam => "Idle RAM", "זיכרון במנוחה", "RAM en reposo";
    ColdStartup => "Cold startup", "הפעלה קרה", "Inicio en frío";
    RenderingPipeline => "Rendering", "צינור תצוגה", "Renderizado";
    Capabilities => "Capabilities", "יכולות", "Capacidades";
    MemoryLess => "95% less memory*", "95% פחות זיכרון*", "95% menos memoria*";
    StartupFaster => "20x faster*", "פי 20 מהיר יותר*", "20 veces más rápido*";
    NativeGpu => "Hardware GPU (120+ FPS)*", "GPU חומרתי (120+ FPS)*", "GPU acelerada (120+ FPS)*";
    NativeCapabilities => "Raw 64-bit execution, x86-64 VM, virtual VRAM GPU, live Python AI decompiler, ChaCha20 encrypted projects", "הרצת 64 סיביות, VM x86-64, GPU VRAM וירטואלי, מתרגם Python AI והצפנת פרויקטים", "Ejecución de 64 bits, VM x86-64, GPU VRAM virtual, descompilador Python IA y proyectos cifrados ChaCha20";
    WebCapabilities => "Text-only editing (baseline)", "עריכת טקסט בלבד (בסיס להשוואה)", "Edición de texto (referencia)";
    UninstallTitle => "R&A Binary IDE — Uninstall", "הסרת R&A Binary IDE", "R&A Binary IDE — desinstalar";
    PurgeButton => "Purge & Uninstall Completely", "ניקוי והסרה מלאה", "Purgar y desinstalar por completo";
    PurgeWarning => "Permanently removes R&A installation files, local data, shortcuts and the uninstall entry.", "מסיר לצמיתות קבצי התקנה, נתונים מקומיים, קיצורי דרך וערך ההסרה של R&A.", "Elimina permanentemente archivos instalados, datos locales, accesos y registro de R&A.";
    PurgeRunning => "Cleaning in progress…", "הניקוי מתבצע…", "Limpiando…";
    PurgeDone => "Cleanup complete", "הניקוי הושלם", "Limpieza completada";
    PurgeFailed => "Cleanup incomplete", "הניקוי לא הושלם", "Limpieza incompleta";
    FilesRemoved => "Files removed", "קבצים שהוסרו", "Archivos eliminados";
    DirsRemoved => "Folders removed", "תיקיות שהוסרו", "Carpetas eliminadas";
    BytesFreed => "Bytes freed", "בתים ששוחררו", "Bytes liberados";
    Elapsed => "Elapsed", "זמן שחלף", "Tiempo transcurrido";
    RegistryClean => "Registry entry removed", "ערך הרישום הוסר", "Registro eliminado";
    CleanupPaths => "Cleanup targets", "יעדי ניקוי", "Rutas de limpieza";
    MenuRun => "Run", "הרצה", "Ejecutar";
    MenuView => "View", "תצוגה", "Vista";
    GlassEffect => "Glass transparency", "שקיפות זכוכית", "Transparencia de vidrio";
    GlassOn => "On", "פעיל", "Activada";
    GlassOff => "Off", "כבוי", "Desactivada";
    BrowseFolder => "Choose folder…", "בחירת תיקייה…", "Elegir carpeta…";
    SetupPayloadMissing => "Place the IDE and uninstaller beside setup.", "מקמו את ה-IDE ואת מסיר ההתקנה לצד קובץ ההתקנה.", "Coloque el IDE y el desinstalador junto a setup.";
    CopyingPayload => "Copying application files", "מעתיק קבצי יישום", "Copiando archivos del programa";
    CreatingShortcuts => "Creating Windows shortcuts", "יוצר קיצורי דרך", "Creando accesos de Windows";
    RegisteringUninstall => "Registering uninstall entry", "רושם ערך הסרה", "Registrando desinstalación";
    Documentation => "Documentation & license", "תיעוד ורישיון", "Documentación y licencia";
    PythonTranslator => "Live Python Translator", "מתרגם Python חי", "Traductor Python en vivo";
    InstantLive => "Instant Live", "תרגום מיידי", "En vivo";
    AiEnhanced => "AI Enhanced", "שיפור AI", "Mejorado con IA";
    RefineWithAi => "Refine with AI", "שיפור באמצעות AI", "Refinar con IA";
    CopyCode => "Copy", "העתקה", "Copiar";
    ApiKeyPlaceholder => "API key", "מפתח API", "Clave API";
    OllamaEndpoint => "Ollama endpoint", "כתובת Ollama", "Endpoint Ollama";
    AiModel => "Model", "מודל", "Modelo";
    AiIdle => "Idle", "מוכן", "Inactivo";
    AiTranslating => "Translating…", "מתרגם…", "Traduciendo…";
    AiReady => "Ready", "מוכן", "Listo";
    AiStale => "Source changed", "הקוד השתנה", "Código modificado";
    AiExplanation => "AI explanation", "הסבר AI", "Explicación de IA";
    OpenTranslator => "Open", "פתיחה", "Abrir";
    PythonPreview => "Python byte representation", "ייצוג בתים ב-Python", "Representación de bytes en Python";
    AccountHint => "Choose a provider or use a local demo profile.", "בחרו ספק או פרופיל הדגמה מקומי.", "Elija un proveedor o un perfil de demostración local.";
    GitHub => "Git & GitHub", "\u{202B}Git ו-GitHub\u{202C}", "Git y GitHub";
    Extensions => "Extensions", "הרחבות", "Extensiones";
    Snapshots => "Local snapshots", "תמונות מצב מקומיות", "Instantáneas locales";
    NoChanges => "No changes", "אין שינויים", "Sin cambios";
    StageCommit => "Stage & Commit", "הוספה ושמירת מצב", "Preparar y confirmar";
    ConnectGitHub => "Connect GitHub Account", "\u{202B}חיבור חשבון GitHub\u{202C}", "Conectar cuenta de GitHub";
    ExtTranslator => "Live Binary-to-Python AI Translator", "\u{202B}מתרגם AI חי מבינארי ל-Python\u{202C}", "Traductor IA de binario a Python";
    ExtDisassembler => "x86-64 Deep Disassembler", "\u{202B}מפרק x86-64 מתקדם\u{202C}", "Desensamblador x86-64 avanzado";
    ExtBuilder => "PE64 Windows Builder", "\u{202B}בונה PE64 ל-Windows\u{202C}", "Compilador PE64 para Windows";
    ExtThemes => "Liquid Glass Theme Pack", "\u{202B}חבילת ערכות Liquid Glass\u{202C}", "Temas Liquid Glass";
    Enabled => "Enabled", "פעיל", "Activada";
    ComingSoon => "Coming soon", "בקרוב", "Próximamente";
    SwitchTheme => "Switch theme", "החלפת ערכה", "Cambiar tema";
}

/// (name, description, category) of each snippet, in library order.
pub const SNIPPET_TEXTS: [(TextKey, TextKey, TextKey); 6] = [
    (TextKey::SnippetPrint, TextKey::DescPrint, TextKey::CategoryIo),
    (TextKey::SnippetRead, TextKey::DescRead, TextKey::CategoryIo),
    (TextKey::SnippetCountdown, TextKey::DescCountdown, TextKey::CategoryFlow),
    (TextKey::SnippetPixel, TextKey::DescPixel, TextKey::CategoryGraphics),
    (TextKey::SnippetCall, TextKey::DescCall, TextKey::CategoryFlow),
    (TextKey::SnippetExit, TextKey::DescExit, TextKey::CategoryProcess),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::snippets;
    use crate::palette::{
        self, ThemeMode, FROSTED_ICE_LIGHT, NEON_MIDNIGHT_DARK,
    };
    use crate::state::IdeState;

    #[test]
    fn every_key_is_translated_in_every_language() {
        for language in Language::ALL {
            for &key in TextKey::ALL {
                let shown = text(language, key)
                    .trim_matches(|c| matches!(c, '\u{202B}' | '\u{202C}' | ' '));
                assert!(!shown.is_empty(), "{language:?} {key:?}");
            }
        }
    }

    #[test]
    fn hebrew_labels_are_hebrew_and_embeddings_are_closed() {
        let hebrew = |c: char| ('\u{0590}'..='\u{05FF}').contains(&c);
        for &key in TextKey::ALL {
            let shown = text(Language::Hebrew, key);
            assert!(shown.chars().any(hebrew), "{key:?}");
            assert_eq!(
                shown.matches('\u{202B}').count(),
                shown.matches('\u{202C}').count(),
                "{key:?}"
            );
        }
        assert_eq!(text(Language::Hebrew, TextKey::Run), "הרצה");
    }

    #[test]
    fn state_cycles_languages_and_reports_direction() {
        let mut state = IdeState::new();
        for (language, rtl, run) in [
            (Language::English, false, "Run"),
            (Language::Hebrew, true, "הרצה"),
            (Language::Spanish, false, "Ejecutar"),
        ] {
            assert_eq!(state.language, language);
            assert_eq!(state.is_rtl(), rtl);
            assert_eq!(state.t(TextKey::Run), run);
            state.cycle_language();
        }
        assert_eq!(state.language, Language::English);
    }

    #[test]
    fn snippet_texts_match_the_library() {
        let library = snippets::library();
        assert_eq!(library.len(), SNIPPET_TEXTS.len());
        for (snippet, (name, _, category)) in library.iter().zip(SNIPPET_TEXTS) {
            assert_eq!(text(Language::English, name), snippet.name);
            assert_eq!(text(Language::English, category), snippet.category);
        }
    }

    #[test]
    fn theme_switching_changes_logo_and_glass_tokens() {
        let dark = ThemeMode::NeonMidnightDark;
        let light = dark.toggled();
        assert_eq!(light, ThemeMode::FrostedIceLight);
        assert_eq!(light.toggled(), dark);
        assert_eq!(dark.tokens(), &NEON_MIDNIGHT_DARK);
        assert_eq!(light.tokens(), &FROSTED_ICE_LIGHT);

        let (d, l) = (dark.tokens(), light.tokens());
        assert_eq!(d.logo_file, "ra-logo-dark.png");
        assert_eq!(l.logo_file, "ra-logo-light.png");
        assert_ne!(d.logo, l.logo);
        for logo in [d.logo, l.logo] {
            assert_eq!(&logo[..4], b"\x89PNG");
        }
        for color in [
            palette::BG_PRIMARY,
            palette::BG_SECONDARY,
            palette::BG_TERTIARY,
            palette::BG_TERMINAL,
            palette::BORDER_SUBTLE,
            palette::TEXT_PRIMARY,
        ] {
            assert_ne!(d.resolve(color, true), l.resolve(color, true));
        }
        assert!(d.shadow_alpha <= 0x28 && l.shadow_alpha <= 0x14);
        // Without desktop blur the window background must be opaque.
        assert_eq!(d.resolve(palette::BG_PRIMARY, false) & 0xFF, 0xFF);
    }

    #[test]
    fn vram_window_follows_the_theme() {
        let dark = NEON_MIDNIGHT_DARK.vram();
        let light = FROSTED_ICE_LIGHT.vram();
        assert_ne!(dark.panel, light.panel);
        assert_ne!(dark.floating_panel, light.floating_panel);
        assert_ne!(dark.border, light.border);
        assert_ne!(dark.title, light.title);
        assert_ne!(dark.footer, light.footer);
    }
}

#[cfg(test)]
#[test]
fn hebrew_visual_order_preserves_latin_tokens() {
    let text = visual_rtl("התקנה");
    assert_eq!(text, "הנקתה");
    let mixed = visual_rtl("הפעל Python עכשיו");
    assert!(mixed.contains("Python"));
    assert!(visual_rtl("עברית (RTL)").contains("(RTL)"));
}
