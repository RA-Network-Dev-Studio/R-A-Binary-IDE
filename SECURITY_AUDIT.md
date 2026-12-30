# R&A Binary IDE — Stage 14 security audit

## Scope and methodology

This local Windows audit covers Stages 1–14, including the binary editor, emulator, disassembler and debugger, virtual GPU and console, workspace and project serialization, encrypted formats, account and AI settings, external process launch, native PE exports, and release installer/portable/uninstaller tooling. It combines source review, boundary checks, regression tests and a dedicated offline adversarial integration suite. The threat model includes hostile binary programs, malformed local files, malicious input, endpoint and command injection, credential leakage through application logging, and accidental or attacker-selected cleanup paths.

## Findings and hardening

| Surface | Risk addressed | Implemented control |
| --- | --- | --- |
| CPU/memory | High — address wrap, partial out-of-bounds writes, division faults | Wrapping x86 effective-address arithmetic; full-range checked access to 64 KiB RAM; instruction fault handling and rollback; explicit divide-by-zero and quotient-overflow faults; masked shift counts. |
| Debugger | High — tight-loop history exhaustion | At most 512 history frames and an 8 MiB accounted snapshot payload budget; oldest frames evicted; bounded input and memory journal ranges. |
| Editor/console/GPU | High — oversized paste or input, invalid VRAM coordinates | Atomic input rejection, ASCII binary validation, maximum 524,288 document bits and 50,000 lines, 1 MiB paste limit, 64 KiB queued stdin, full syscall buffer validation, checked VRAM indexing. |
| Project format | High — traversal, Windows device aliases, allocation bombs | Component validation, case-insensitive collision detection, maximum depth 16, maximum 1,024 nodes, 4 MiB per file, 50,000 lines, 32 MiB project payload; size/count checks before allocation, checked bounded reads and atomic writes. |
| Cryptography | High — tampering and residual derived secrets | AEAD authentication, fixed-length constant-time tag comparison, volatile zeroization of derived keys and intermediate key buffers, strict header and payload validation. |
| Installer/uninstaller | Critical — unintended recursive deletion, junctions, unsafe self-delete | Product-specific target allowlist, complete plan preflight before deletion, protected system/profile roots, reparse-point inspection, exact portable/shortcut scopes, validated self-delete with executable identity and hash. |
| OAuth | High — injection, redirect manipulation, credential disclosure | Exact Google/GitHub HTTPS authorization endpoints, structured query validation, loopback-only callback, unique fields with state and PKCE, HTTPS-only token requests with redirects disabled, bounded responses and direct Windows browser launch. |
| AI/commands | High — SSRF, shell/header injection, resource flood | Fixed HTTPS cloud API destinations; local Ollama restricted to loopback and safe URL syntax; curl protocol and response limits, disabled curl configuration and local proxies, direct argument invocation, bounded credentials and request input. |
| Logs/settings | Medium — secret leakage and corrupt startup state | Credential replacement before log storage, control/bidi filtering, message length caps, bounded config reads and safe fallback on invalid data. |
| PE32+ exports | High — malformed machine code or relocation overflow | Structured translation errors, checked decoder/relocation bounds, 64 KiB code limit (stricter than the requested 16 MiB), instruction-aware syscall recognition, existing native Windows execution regressions. |

Windows path and reparse-point controls follow [Windows file naming guidance](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file) and [reparse-point guidance](https://learn.microsoft.com/en-us/windows/win32/fileio/reparse-points). Network validation is informed by [OWASP SSRF prevention](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html) and [RFC 8252](https://datatracker.ietf.org/doc/rfc8252/).

## Adversarial verification

The dedicated integration target is tests/red_team_security.rs. All 15 named tests passed in the initial run.

| Test | Attack attempt covered | Initial result |
| --- | --- | --- |
| attack_cpu_oob_and_integer_overflow_memory_access | Extreme addresses and SIB arithmetic, boundary-crossing memory accesses | PASS |
| attack_cpu_div_by_zero_and_signed_min_overflow | Unsigned zero divisor and signed minimum divided by -1 | PASS |
| attack_cpu_endless_loop_history_exhaustion | Repeated execution and snapshot retention | PASS |
| attack_project_zip_slip_path_traversal | Traversal, rooted paths, Windows device names and invalid components | PASS |
| attack_project_oom_allocation_bomb | Authenticated malicious payload lengths/counts and huge claimed header fields | PASS |
| attack_crypto_bit_flip_header_nonce_ciphertext_tag | Modification of authenticated format regions | PASS |
| attack_sweeper_refuses_system_and_user_root_directories | Protected Windows/profile root targets and no-touch preflight | PASS |
| attack_ai_client_url_ssrf_and_command_injection | Remote or non-HTTP endpoints, shell syntax and header controls | PASS |
| attack_oauth_url_scheme_and_injection_guard | Untrusted authorization URLs and malformed callback/client fields | PASS |
| attack_pe64_malformed_and_oversized_payloads | Truncation, false syscall bytes in immediate values and oversize | PASS |
| attack_binary_editor_malicious_paste_flood | Unicode controls, invalid paste and oversized input | PASS |
| attack_stdin_buffer_flood_and_overflow | Input queue flood and syscall buffer bounds | PASS |
| attack_vram_out_of_bounds_coordinates | Off-screen 65,535 coordinates | PASS |
| attack_log_redaction_never_leaks_api_keys | Raw configured provider key in application log | PASS |
| attack_corrupt_session_and_settings_files | Malformed and oversized persistent settings | PASS |

The signed quotient overflow uses the emulator's distinct DivideError fault; division by zero uses DivideByZero. Both are handled without host panic. The archive format and Cargo.lock are preserved.

## Residual trust boundaries

- The legacy default project encryption key is public and provides authenticated format protection but cannot ensure confidentiality against a party who knows that key. Existing compatibility is retained and the IDE warns when saving with it.
- Existing AI configuration persists provider credentials locally. Application log redaction protects logs; a same-user process with access to the configuration file can still read it.
- Path checks reject reparse points and unsafe targets. Concurrent filesystem changes by a privileged or same-user adversary between pathname validation and operation remain a residual race risk.
- Native exported programs run directly under the Windows user security context. The emulator's memory sandbox does not apply to those executables. The release builder likewise assumes trusted project sources, Cargo and build scripts.
- The audit uses local automated tests with offline network fixtures and disposable paths. It does not establish exhaustive exploit resistance, externally certified penetration testing, or live cloud-provider interoperability.
- Locked transitive dependency proc-macro-error2 2.0.1 emits an existing Cargo future-incompatibility advisory. Removing it would require a dependency change; dependency versions are preserved.

## Reproduction

Run these commands in the project root on Windows:

    cargo test --locked
    cargo check --all-targets --locked
    cargo build --release --locked --bins

The release suite comprises ra-binary-ide.exe, ra-binary-ide-setup.exe, ra-binary-ide-portable.exe and uninstall.exe. The final source archive excludes target/ and .git/.

## Final Windows verification

- cargo test --locked: 117 core tests and 15 adversarial tests passed, 132 total, zero failed.
- cargo check --all-targets --locked: succeeded.
- cargo build --release --locked --bins: succeeded for all four executables.
- Disposable native portable-uninstall smoke test: exit code 0; portable executable, its data directory and the uninstaller itself removed; unrelated sibling file retained. No installed application or user data was targeted.
- No application compilation warnings or errors. Cargo reported the existing locked dependency future-incompatibility advisory described above.
- Cargo.lock SHA-256: 51F0D59AF9F59AA2CA9AF65D3D91B7DB5A8839043A61BEBBB7A033F2968E359B.
