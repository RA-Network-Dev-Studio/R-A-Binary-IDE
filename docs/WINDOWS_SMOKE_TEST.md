# Windows release smoke test

Tested the packaged ra-binary-ide.exe on Windows in an isolated export directory, using the GPUI interface. No existing personal workspace or installed files were modified.

| Feature / stages | Observed result |
| --- | --- |
| 1–4: editor, VM, disassembly, execution, breakpoint, rewind | Hello Console printed HELLO and halted at step 8; Back restored step 7; Counter Loop paused at 0x0007 and showed RCX=10. |
| 5: console input/output | Interactive Echo waited for input, accepted SmokeTest, printed Hello, SmokeTest and exited with code 0. |
| 6: GPU | Pixel Gradient ran at MAX, completed 65,797 instructions and rendered the full 64×64 RGBA gradient. |
| 7: snippets, save, export | Print String inserted 29 bytes; workspace saved; raw binary exported 39 bytes; Build EXE produced a 2,560-byte native Windows program. |
| 8: presentation and localization | Neon Midnight, Frosted Ice, English, Hebrew RTL and Spanish LTR rendered; mirrored inspector, translator and Explorer observed. |
| 9: project explorer / menus | Explorer tree and File menu rendered; encrypted project save completed and wrote project.ra-bin-proj. |
| 10: settings | Appearance and language toggles worked; Run shortcut changed from F5 to F6 and Reset Defaults restored F5 immediately; Account and Danger Zone pages inspected. |
| 11: Python and AI | Instant Live generated syntax-highlighted Python; AI Enhanced displayed Google, Groq and Ollama controls; Ollama default endpoint/model loaded. |
| 12–13: release and native export | In-IDE release builder succeeded and displayed sizes for all four binaries. Native exported Hello Console printed HELLO and returned 0 when executed from the Windows terminal. |
| 14: security | Prior automated adversarial verification and disposable portable uninstall smoke test passed; UI displayed the legacy project key confidentiality notice. |

## Fixed during smoke testing

Updated the startup banner to advertise Stage 14 instead of Stage 13.

## Verification boundaries

The smoke test covered representative workflows across the 14 stages. Real OAuth authentication, paid cloud AI calls, full installation or system uninstallation, destructive factory reset, all other shortcut presets, and every malformed-input case were not performed through the live interface. The automated tests cover local sessions, settings, project formats, PE translation, uninstaller guards and adversarial cases separately. No account credentials were used. Screenshots are authentic window captures with local filesystem paths obscured for publication.

The existing Cargo future-incompatibility advisory for proc-macro-error2 2.0.1 remains under the preserved lockfile.

Final rebuild: 117 core + 15 red-team tests passed; locked all-targets check and release build succeeded. The rebuilt executable was launched again, displayed the corrected Stage 14 banner, and ran Hello Console to completion.

## Windows UI polish and standalone setup

- Embedded the R&A logo as Windows icon resource 1 in all four executables and confirmed Windows extracted an associated icon for each.
- Verified titlebar dragging on the setup window by observing its position move 140 pixels horizontally and 73 vertically.
- Verified the new in-window IDE theme/language menus switch Neon Midnight/Frosted Ice and English, Hebrew, and Spanish directly.
- Verified Hebrew labels use visual bidi ordering and retain Latin terms and mirrored parentheses.
- Opened the standalone setup wizard and its native folder dialog, and verified the Install button appears in the bottom navigation. The real installation and registry changes were not triggered in this UI test.
- Ran the existing isolated installer payload test with only the setup executable present. Also launched a disposable copy of setup named ra-binary-ide.exe and confirmed the standard IDE window appeared; a copy named uninstall.exe returned exit 2 for a harmless invalid-argument test, confirming dispatch.
- Rebuilt and passed 118 core tests plus 15 red-team tests. The existing dependency advisory remains; the existing locked unicode-bidi version was made a direct dependency to support the rendering correction.
- Replaced the gallery captures with the updated titlebar, and added setup and menu screenshots. Local filesystem paths are obscured.

## Enterprise interface refresh

Verified the rebuilt Windows desktop executable shows exactly four application menus, no additional top toolbar, and a bottom status line. Loaded Hello Console through Run and executed it using F5; it printed HELLO and halted at step 8. Opened the appearance page and switched Glass on and off, selected Light, and opened the live Python translator via View. The File menu exposes project, raw binary and release-build commands including the legacy workspace save/load commands. The locked verification again passed 118 core and 15 adversarial tests; no application-level warnings or errors, with the pre-existing Cargo dependency advisory.
