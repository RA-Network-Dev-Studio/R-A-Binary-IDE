<div align="center">
  <img src="assets/logos/ra-logo-dark.png" alt="R&A Binary IDE logo" width="136">

# R&A Binary IDE

**Build at the bit level. Debug in both directions. Translate to Python.**

A native Windows x86-64 binary development environment written in Rust and GPUI.

![Windows x64](https://img.shields.io/badge/Windows-x64-0078D4)
![Rust](https://img.shields.io/badge/Rust-stable-D56735)
![GPUI](https://img.shields.io/badge/GPUI-0.2.2-7167E8)
![Final release](https://img.shields.io/badge/Stage-14-16A085)
![Tests](https://img.shields.io/badge/Tests-133%20passed-2E8555)

</div>

![Dark IDE running Hello Console](docs/screenshots/enterprise-dark.jpg)

## What you can do

- Edit raw binary instructions with immediate hexadecimal and x86-64 disassembly.
- Run, pause, step and rewind in a 64 KiB virtual machine; inspect CPU registers, flags, RAM and stack.
- Set breakpoints, use interactive input/output, and experiment with the virtual GPU.
- Assemble programs from built-in snippets and templates, organize files in the Explorer and save authenticated project archives.
- Translate instructions into readable Python as you edit, or request optional AI refinement with Google AI Studio, Groq or local Ollama.
- Export raw machine code and native Windows console executables with translated read, write and exit syscalls.
- Customize dark/light appearance, glass transparency (enabled by default), language, execution speed and keyboard shortcuts.
- Build the Windows installer, portable application and uninstaller directly from the IDE.

## Quick start

Download the Windows executables from [Final Release V2](https://github.com/RA-Network-Dev-Studio/R-A-Binary-IDE/releases/tag/v0.4.0-final-v2).

| Download | Purpose |
| --- | --- |
| [ra-binary-ide-setup.exe](https://github.com/RA-Network-Dev-Studio/R-A-Binary-IDE/releases/download/v0.4.0-final-v2/ra-binary-ide-setup.exe) | Installation wizard |
| [ra-binary-ide-portable.exe](https://github.com/RA-Network-Dev-Studio/R-A-Binary-IDE/releases/download/v0.4.0-final-v2/ra-binary-ide-portable.exe) | Standalone portable application |
| [uninstall.exe](https://github.com/RA-Network-Dev-Studio/R-A-Binary-IDE/releases/download/v0.4.0-final-v2/uninstall.exe) | Scoped uninstaller |

For a standard installation, download and run the self-contained setup executable. Choose the destination folder using the native folder picker. For portable use, run the portable executable directly; its data is stored beside it in RA-Portable-Data.

1. Open **Run → Hello Console**, then press **F5**.
2. Try **Counter Loop** with a breakpoint, or **Pixel Gradient** to see the virtual GPU.
3. Press **Ctrl+P** to open the live Python translator.

The compact titlebar has four application menus: File, Run, View and Settings. Drag the brand or empty titlebar space to move the window. Settings offers dark/light appearance, glass transparency, and direct language selection.

## Screenshots

| Light workspace | Live Python translator |
| --- | --- |
| ![Light theme](docs/screenshots/enterprise-light.jpg) | ![Python translation](docs/screenshots/enterprise-translator.jpg) |

![Settings with optional Glass transparency](docs/screenshots/enterprise-settings.jpg)

The screenshots show the redesigned Windows interface. Glass transparency can be switched on or off in Settings.

## Default keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| F5 | Run / Pause |
| F10 | Step forward |
| Shift+F10 | Step back |
| F9 | Toggle breakpoint |
| Ctrl+R | Reset VM |
| Ctrl+P | Toggle Python translator |
| Esc | Close the active overlay |

The Settings Center allows shortcut presets to be customized.

## Python and AI

Instant Live is deterministic and works offline. AI Enhanced is optional. Configure a provider in the translator panel and click Refine with AI to submit the current program and draft Python.

| Provider | Configuration |
| --- | --- |
| Google AI Studio | Gemini model and API key |
| Groq | Chat Completions model and API key |
| Ollama | Local endpoint, default http://localhost:11434/api/generate, and installed model |

Review AI output before executing it. Keep your local AI configuration private because it contains API credentials.

## Build from source

Install stable Rust with the Windows MSVC toolchain, Visual Studio C++ Build Tools and Windows SDK.

    cargo test --locked
    cargo check --all-targets --locked
    cargo build --release --locked --bins
    cargo run --locked

The IDE pins GPUI 0.2.2. Release executables are produced under target/release.

| Executable | Purpose |
| --- | --- |
| ra-binary-ide.exe | Desktop application |
| ra-binary-ide-setup.exe | Installer |
| ra-binary-ide-portable.exe | Portable edition |
| uninstall.exe | Scoped uninstaller |

File → Build Release Suite (3 EXEs) builds the suite in a background worker and copies all four executables to the configured export directory.

## Architecture

| Module | Responsibility |
| --- | --- |
| src/cpu | x86-64 decoding, emulation, memory and execution history |
| src/gpu | Virtual framebuffer and hardware interrupts |
| src/console | Virtual console and terminal I/O |
| src/editor / src/project | Binary documents, workspace tree and encrypted formats |
| src/translator | Python translation and optional AI providers |
| src/auth | Loopback OAuth and local account sessions |
| src/export | Raw binary and native PE32+ exports |
| src/release | Installer, release builder and scoped cleanup |
| src/ui | GPUI desktop panels, themes and localization |

## Security and verification

Stage 14 adds bounded memory and input handling, strict archive path validation, authenticated project parsing, credential-safe logging, endpoint allowlisting and uninstall safeguards.

The Windows verification includes 118 core tests and 15 adversarial tests. See the [security audit](SECURITY_AUDIT.md) and [Windows smoke-test report](docs/WINDOWS_SMOKE_TEST.md) for the exact scope and limitations. The current locked dependency set emits an existing Cargo future-compatibility advisory.

Native exports run under the Windows user security context. The legacy built-in project key is public; use a private password where supported for confidentiality. Keep credentials and runtime exports out of Git.

## Documentation

- [Detailed user guide](docs/USER_GUIDE.md)
- [Stage 14 security audit](SECURITY_AUDIT.md)
- [Windows smoke-test report](docs/WINDOWS_SMOKE_TEST.md)

## License

R&A Binary IDE is distributed under the [R&A Software License & Terms of Use](LICENSE.txt). Third-party components remain subject to their applicable licenses.

<p align="center"><strong>R&A Binary IDE · Final Release V2</strong></p>
