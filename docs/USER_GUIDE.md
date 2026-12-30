# R&A Binary IDE (Stage 8)

A 64-bit binary code IDE built on GPUI: an interactive binary editor with live
disassembly, running on a pure-Rust x86-64 emulator, with a snippet library and
`.bin` / `.exe` export.

```sh
cargo test      # all unit tests (builds GPUI)
cargo run

# The same tests without building GPUI:
rustc --edition 2021 --test core_tests.rs -o /tmp/core_tests && /tmp/core_tests
```

## Stages

| Stage | Contents |
| --- | --- |
| 1-4 | Binary editor with live disassembly, x86-64 emulator, templates, breakpoints and time-travel debugger |
| 5 | Interactive console: STDOUT, STDIN, ANSI colors |
| 6 | Virtual GPU and VRAM display |
| 7 | Snippet library, `.bin` / `.exe` export, save and load |
| 8 | R&A branding, Liquid Glass themes, custom titlebar, English / Hebrew / Spanish |

The templates, cycled with the toolbar selector, are Empty Binary, Hello Console,
Counter Loop, Pixel Gradient and Interactive Echo.

## Liquid Glass themes

The titlebar pill switches between **Neon Midnight** (dark) and **Frosted Ice**
(light); each has its own R&A logo. Panels are translucent cards with 18px
corners, a 1px border, a specular top rim and a faint shadow (alpha at most
0x28 dark, 0x14 light). Windows and macOS blur the desktop behind the window;
elsewhere the window background is opaque. Tokens live in `src/palette.rs`.
The GPU window's chrome follows the theme; framebuffer pixels never do.

The 42px transparent glass titlebar has physical-left red, yellow and green window controls. Windows uses direct GPUI click events; macOS uses native traffic lights. The separate drag area retains system hit-testing.

## Languages and direction

The language pill cycles English (LTR), עברית (RTL) and Español (LTR). Strings
live in `src/i18n.rs`. Hebrew mirrors the titlebar, toolbar, panel headers and
the editor/inspector split.

Bits, addresses, registers, RAM and stack rows, disassembly, editor columns and
terminal output stay left to right in every language. Console messages, system
logs, editor validation warnings and file contents stay in English.

## Editor

Click the editor to focus it. Type `0` / `1`; use arrows, Home, End,
Backspace, Delete and Enter; paste with Ctrl+V (Cmd+V on macOS). Whitespace and
underscores are stripped from pasted text, so multi-line pastes join onto the
current line. Click the left margin to toggle a breakpoint: Run
stops in front of that line's first instruction. Step executes one
instruction and follows control flow. Run executes at the selected speed (MAX
runs up to 10,000 instructions per frame). Editing while running pauses; editing
a paused program patches its code and keeps the registers.

Each template is its own buffer: cycling the selector keeps your edits.

## Snippets

**+ Snippet** opens the library. Clicking an entry inserts it after the cursor
line, or into that line if it is empty, and moves the cursor to its end, so
clicks stack in order. Esc closes the drawer.

| Snippet | What it does |
| --- | --- |
| Print String | sys_write of `HI` (stored inline and jumped over) |
| Read Stdin Input | sys_read of up to 64 bytes to 0x2000 |
| Countdown Loop | RCX from 10 to 0 |
| Plot VRAM Pixel | INT 0x10 AH=0C at (32, 32) |
| Function Call & Return | CALL, `push rbp` frame, RET, then continues |
| Clean Exit | sys_exit(0) |

Jumps are relative and are not adjusted: inserting inside an existing loop
changes where its jump lands.

## Save, load and export

Files go to `./exports` (relative to where the IDE was started). Set
`BINARY_IDE_EXPORT_DIR` to use another directory. The console shows the full
path and size. Existing files are overwritten.

| Button | File | Contents |
| --- | --- | --- |
| Save / Load | `workspace.bs64` | The open buffer: lines, breakpoints, annotations |
| Export .BIN | `program.bin` | Raw machine code, loaded at address 0 in the VM |
| Build .EXE | `program.exe` | Windows x86-64 console program (PE32+) |

Load replaces the open buffer and first copies it to `autosave.bs64` if it
differs. To recover it, rename that file to `workspace.bs64` and press Load.
Export and Build refuse an empty program or an incomplete byte.

A `.bs64` file is plain text: one editor line per text line, `*` in front marks
a breakpoint, text after `;` is an annotation and lines starting `#` are
comments.

### The `.exe`

Run it from a terminal:

```bat
exports\program.exe
echo %ERRORLEVEL%
```

A stub zeroes the general registers (except RSP), CALLs your code, prints
`RAX=0x................` if stdout is a console, and exits with the low 32 bits
of RAX. End with `RET`, or run off the end.

The native builder translates reachable Linux-style syscalls for read, write,
and exit through KERNEL32 APIs. Hello Console and Interactive Echo run as
standalone Windows programs with inline strings and syscall buffers supported.
Hardware interrupts (BIOS/DOS) and HLT remain VM-only and receive warnings.
Direct low-address memory dereferences outside syscall buffers still require
native addresses.

Layout: image base 0x140000000, entry 0x140001000, relocated user code starting
at 0x140001100 followed by a RET fallback and the syscall dispatcher. The
executable contains read/execute .text, the KERNEL32 .idata imports, and a
64 KiB read/write .data region for VM buffer offsets. Native exports are
unsigned.

## The machine

- 64 KiB RAM: code and data 0x0000-0x7FFF, VRAM 0x8000-0xBFFF, stack 0xC000-0xFFFF with RSP starting at 0xFFF0. The regions are a
  convention and are not protected from each other.

| Address | Region |
| --- | --- |
| 0x0000-0x7FFF | Code and data |
| 0x8000-0xBFFF | VRAM (16 KiB) |
| 0xC000-0xFFFF | Stack, growing down from 0xFFF0 |

- The program stops on HLT, sys_exit, a fault, RET with RSP at 0xFFF0, or when
  RIP reaches the end of the program.
- Syscalls: read (0, fd 0, waits for the console), write (1, fd 1 or 2), exit
  (60). Others return -ENOSYS. INT3 pauses like a breakpoint.
- Keyboard interrupts: INT 0x16 (AH=00/10 read, 01/11 status) and INT 0x21
  (AH=01/07/08 character, 0A line). Enter reads as CR there.
- Each editor line is disassembled on its own, so an instruction split across
  lines shows as `db` although it still executes.
- Not implemented: segment, LOCK and REP prefixes, the 0x67 prefix, RCL/RCR,
  string instructions, SETcc, CMOVcc, floating point and SIMD.

## Console

Click the console to focus it; it takes focus by itself when a program waits
for input. Type, then press Enter. Backspace edits, Ctrl+V pastes (Cmd+V on
macOS) and Ctrl+C aborts a running or waiting program. Pop Out opens the
large view; Escape or Dock closes it. ANSI SGR 0, 1, 22, 30-37, 39 and 90-97
are rendered; other escape sequences are discarded.

Step Back over a read returns the input to the queue, so stepping forward
replays it without asking again. Reset discards it.

## Virtual GPU

VRAM is shown as 64x64 RGBA (4 bytes per pixel, alpha blended over black) or
128x128 indexed (1 byte per pixel, xterm 256-color palette). INT 0x10: AH=00
sets the mode (AL=0 or 1) and clears; AH=06 fills with AL or EBX=0xRRGGBBAA;
AH=0C plots at CX,DX with the same color registers.

The display opens on a run's first VRAM write. Esc closes it. Zoom 4x and 6x
give a 256 or 384 pixel screen in both modes. Loading Pixel Gradient selects
MAX speed, and leaving it restores the previous speed. Clear VRAM discards the
step history.

| Mode | Pixel address |
| --- | --- |
| 64x64 RGBA | 0x8000 + (y * 64 + x) * 4, bytes R, G, B, A |
| 128x128 indexed | 0x8000 + y * 128 + x |

## Debugger

| Key | Action |
| --- | --- |
| F5 | Run / Pause |
| F10 | Step one instruction |
| Shift+F10 | Step back one instruction |
| F9 | Toggle a breakpoint on the cursor line |
| Ctrl+R (Cmd+R on macOS) | Reset |
| Esc | Dock the console, else close snippets, else close the display |

- Step Back rewinds up to 512 instructions: registers, flags, RIP, RAM and the
  program's console output. IDE messages stay in the console.
- Editing the program bytes discards the history.
- The inspector shows the step counter and RIP, marks modified registers and
  flags, highlights the last RAM write in amber, and lists the stack in the
  STACK view.

## Verification status

Stage 10 uses Cargo to run the core test harness and verify the GPUI application.

```sh
cargo check --all-targets
cargo test
```

Then check by eye: Hebrew shaping and ordering, window drag and caption buttons
on each platform, and the layout at the 1180x700 minimum size.

## Build prerequisites

- A recent stable Rust toolchain.
- Windows: MSVC build tools and the Windows SDK (GPUI needs its shader compiler).
- macOS: Xcode with the command line tools.
- Linux: a Vulkan driver and development packages for Wayland, X11,
  xkbcommon (including xkbcommon-x11), fontconfig, FreeType and OpenSSL.

## Stage 9C: menus, drawers and standalone `.ra-bin`

- **File ▾** holds new file/folder, `.ra-bin` save/load (`exports/program.ra-bin`),
  encrypted project save/open, `.BIN` export and `.EXE` build.
- **Git & GitHub** lists `.ra-bin` changes against an in-memory snapshot. It does
  not run Git or contact GitHub, and snapshots are lost on exit.
- **Settings** and the account avatar open the three-page Stage 10 settings center.
- `Esc` closes one layer at a time, starting with the menu.

## Stage 10: Settings center

- The Account page supports Google and GitHub browser sign-in and instant local demo
  profiles. The active profile is stored in `exports/account.session`; access tokens
  and OAuth client secrets are not persisted.
- Configure `RA_GOOGLE_CLIENT_ID` / `RA_GITHUB_CLIENT_ID` before launching when
  using real OAuth. Register a desktop/loopback OAuth application with a
  `http://127.0.0.1:<port>/callback` redirect and provide
  `RA_GOOGLE_CLIENT_SECRET` / `RA_GITHUB_CLIENT_SECRET` if the provider requires
  it. The IDE selects a free loopback port and uses an authorization code with PKCE
  and a random state. Provider registration and valid credentials are required.
- General settings persist theme, language, shortcuts and execution speed in
  `exports/settings.cfg`. Shortcut presets are applied immediately.
- Danger Zone requires two clicks to clear the open workspace and preferences or
  launch an existing `uninstall.exe`. Exported project files are retained.
  The uninstall executable is supplied by the release builder.


## Stage 11: Live Python Translator & AI Assistant

Open the docked translator from the Python button, Extensions drawer, or the
customizable Ctrl+P shortcut. Instant Live uses the existing VM decoder, maps
generated lines back to binary editor rows, and updates as the document changes.
Structurally nested backward branches become Python loops. Other control flow
uses explicit address branches and function calls. Generated Python includes
virtual RAM, registers, I/O and VRAM helpers.

AI Enhanced sends the current binary hex, disassembly and deterministic draft
when Refine with AI is clicked. Configure a provider:

- Google AI Studio uses the Gemini Developer API with the configurable
  gemini-flash-latest model and an API key.
- Groq uses Chat Completions with llama-3.3-70b-versatile and an API key.
- Ollama defaults to http://localhost:11434/api/generate. Start Ollama and install
  qwen2.5-coder:7b or select another installed model. No API key is required.

Provider settings are stored in exports/ai_config.cfg in the configured export
directory. API keys are masked in the interface. Keep this runtime file private
because it contains credentials. Factory reset removes it. AI responses include
Python and a separate explanation. Instant Live retains the deterministic source
line mapping. Generated AI code is displayed for review and copy.

Windows curl.exe runs in a background worker using the existing dependency set.


## Stage 12: Windows release suite

Build all four Windows executables from the existing locked dependency set:

    cargo build --release --bins --locked
    cargo test --locked
    cargo check --all-targets --locked

The GitHub release distributes ra-binary-ide-setup.exe, ra-binary-ide-portable.exe and uninstall.exe. Setup is self-contained and can install its own executable as the IDE and uninstaller; adjacent desktop, portable or uninstaller executables are used when available. The native folder picker selects the installation destination. Source builds additionally produce the standard executable directly.

Setup is a four-page native GPUI wizard. Accept the R&A terms, select a dedicated
empty installation directory (default %LOCALAPPDATA%/R&A/BinaryIDE), and install.
Setup copies the application, writes its release marker and documentation,
creates per-user Desktop and Start Menu shortcuts, and registers the Windows
uninstall entry. An existing registered installation can be updated in place.
Comparison values in the wizard are illustrative supplied estimates.

The portable executable can be used on its own. Its settings, account, AI
configuration, saved workspaces and exports live in RA-Portable-Data beside the
executable. Portable mode also applies when RA_PORTABLE_MODE=1. The portable
instance ignores the usual export-directory override.

The installed IDE Danger Zone launches its adjacent uninstall.exe with --purge
after the two-step confirmation. An installed uninstaller can be opened as a
GPUI window or invoked with --purge / --silent. Cleanup is scoped to the marked
installation, R&A BinaryIDE data, matching R&A shortcuts and matching temporary
artifacts; other R&A product directories and unrelated files remain untouched.
Directory links are removed without following their targets. A portable
uninstall with --portable --purge operates only on its adjacent portable
executable and data, with no Windows registry cleanup. Installed and dedicated
portable uninstall copies schedule self-removal on exit.


## Stage 13: Native Windows syscall exports and release builder

Build .EXE generates a native 64-bit Windows console executable. Reachable
Linux-style syscalls 0 (read), 1 (write), and 60 (exit) are rewritten into
calls to a Windows ABI dispatcher. The dispatcher maps the VM's numeric
buffer offsets to the image's dedicated 64 KiB read/write section and accepts
relocated native pointers to inline data. It uses console APIs and file API
fallbacks for redirected stdin/stdout/stderr. Unsupported syscall numbers
return a negative ENOSYS result. HLT and BIOS/DOS interrupts remain VM-only.

The decoder follows direct control-flow edges, relocates branch targets and
RIP-relative displacements, and widens short branches when necessary. Bytes
inside immediate operands and unreachable inline data are preserved. Arbitrary
indirect code targets, self-modifying programs and direct low-address memory
dereferences outside the translated syscall buffer interface are not a complete
native virtualization of the VM.

File > Build Release Suite (3 EXEs), or the adjacent Build toolbar action,
runs cargo build --release --locked --bins in the source checkout in a background
worker and reports progress and final sizes to Console. The four executables
and README/license sidecars are copied to the export directory's release
subfolder. A source checkout and Cargo toolchain are needed; if discovery
fails, set RA_PROJECT_ROOT to the checkout. Running from a Cargo release
artifact uses an isolated target directory to avoid Windows file locking.
