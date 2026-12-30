//! Starter programs as x86-64 machine code, one instruction per line.
//! The editor shows live disassembly; the notes here document the source.

use super::{BinaryDocument, BinaryLine};

type Listing = &'static [(&'static [u8], &'static str)];

/// Linux `write` then `exit`. The message follows the code.
const HELLO_CONSOLE: Listing = &[
    (
        &[0xB8, 0x01, 0x00, 0x00, 0x00],
        "mov eax, 1        ; sys_write",
    ),
    (
        &[0xBF, 0x01, 0x00, 0x00, 0x00],
        "mov edi, 1        ; stdout",
    ),
    (
        &[0x48, 0x8D, 0x35, 0x10, 0x00, 0x00, 0x00],
        "lea rsi, [rip+16] ; message",
    ),
    (
        &[0xBA, 0x06, 0x00, 0x00, 0x00],
        "mov edx, 6        ; length",
    ),
    (&[0x0F, 0x05], "syscall"),
    (
        &[0xB8, 0x3C, 0x00, 0x00, 0x00],
        "mov eax, 60       ; sys_exit",
    ),
    (&[0x31, 0xFF], "xor edi, edi"),
    (&[0x0F, 0x05], "syscall"),
    (b"HELLO\n", "db \"HELLO\", 10    ; data"),
];

/// Counts RAX up to ten.
const COUNTER_LOOP: Listing = &[
    (&[0x31, 0xC0], "xor eax, eax"),
    (&[0xB9, 0x0A, 0x00, 0x00, 0x00], "mov ecx, 10"),
    (&[0x48, 0xFF, 0xC0], "inc rax           ; loop:"),
    (&[0xFF, 0xC9], "dec ecx"),
    (&[0x75, 0xF9], "jnz loop"),
    (&[0xF4], "hlt"),
];

/// Draws a 64x64 true-color gradient straight into VRAM.
const PIXEL_GRADIENT: Listing = &[
    (&[0x31, 0xC0], "xor eax, eax        ; AH=0 AL=0"),
    (&[0xCD, 0x10], "int 0x10            ; 64x64 RGBA"),
    (&[0xBF, 0x00, 0x80, 0x00, 0x00], "mov edi, 0x8000     ; VRAM"),
    (&[0x31, 0xD2], "xor edx, edx        ; y"),
    (&[0x31, 0xC9], "xor ecx, ecx        ; row: x"),
    (&[0x89, 0xC8], "mov eax, ecx        ; pixel:"),
    (&[0xC1, 0xE0, 0x02], "shl eax, 2"),
    (&[0x88, 0x07], "mov [rdi], al       ; red = x*4"),
    (&[0x89, 0xD0], "mov eax, edx"),
    (&[0xC1, 0xE0, 0x02], "shl eax, 2"),
    (&[0x88, 0x47, 0x01], "mov [rdi+1], al     ; green = y*4"),
    (&[0x89, 0xC8], "mov eax, ecx"),
    (&[0x01, 0xD0], "add eax, edx"),
    (&[0x01, 0xC0], "add eax, eax"),
    (&[0xF6, 0xD0], "not al"),
    (&[0x88, 0x47, 0x02], "mov [rdi+2], al     ; blue = 255-2(x+y)"),
    (&[0xC6, 0x47, 0x03, 0xFF], "mov byte [rdi+3], 255"),
    (&[0x48, 0x83, 0xC7, 0x04], "add rdi, 4"),
    (&[0xFF, 0xC1], "inc ecx"),
    (&[0x83, 0xF9, 0x40], "cmp ecx, 64"),
    (&[0x75, 0xD7], "jne pixel"),
    (&[0xFF, 0xC2], "inc edx"),
    (&[0x83, 0xFA, 0x40], "cmp edx, 64"),
    (&[0x75, 0xCE], "jne row"),
    (&[0xF4], "hlt"),
];

/// Asks for a name over STDIN and greets it, in color.
const INTERACTIVE_ECHO: Listing = &[
    (&[0xB8, 0x01, 0, 0, 0], "mov eax, 1        ; sys_write"),
    (&[0xBF, 0x01, 0, 0, 0], "mov edi, 1        ; stdout"),
    (&[0x48, 0x8D, 0x35, 0x4D, 0, 0, 0], "lea rsi, [rip+77] ; prompt"),
    (&[0xBA, 0x19, 0, 0, 0], "mov edx, 25"),
    (&[0x0F, 0x05], "syscall"),
    (&[0x31, 0xC0], "xor eax, eax      ; sys_read"),
    (&[0x31, 0xFF], "xor edi, edi      ; stdin"),
    (&[0xBE, 0x00, 0x20, 0, 0], "mov esi, 0x2000   ; buffer"),
    (&[0xBA, 0x40, 0, 0, 0], "mov edx, 64       ; capacity"),
    (&[0x0F, 0x05], "syscall"),
    (&[0x89, 0xC3], "mov ebx, eax      ; length read"),
    (&[0xB8, 0x01, 0, 0, 0], "mov eax, 1"),
    (&[0xBF, 0x01, 0, 0, 0], "mov edi, 1"),
    (&[0x48, 0x8D, 0x35, 0x3C, 0, 0, 0], "lea rsi, [rip+60] ; greeting"),
    (&[0xBA, 0x10, 0, 0, 0], "mov edx, 16"),
    (&[0x0F, 0x05], "syscall"),
    (&[0xB8, 0x01, 0, 0, 0], "mov eax, 1"),
    (&[0xBF, 0x01, 0, 0, 0], "mov edi, 1"),
    (&[0xBE, 0x00, 0x20, 0, 0], "mov esi, 0x2000"),
    (&[0x89, 0xDA], "mov edx, ebx"),
    (&[0x0F, 0x05], "syscall"),
    (&[0xB8, 0x3C, 0, 0, 0], "mov eax, 60       ; sys_exit"),
    (&[0x31, 0xFF], "xor edi, edi"),
    (&[0x0F, 0x05], "syscall"),
    (b"\x1b[36mType your name: \x1b[0m", "db prompt"),
    (b"\x1b[32mHello, \x1b[0m", "db greeting"),
];

fn build(listing: Listing) -> BinaryDocument {
    BinaryDocument::from_lines(
        listing
            .iter()
            .map(|&(bytes, note)| BinaryLine::from_bytes(bytes, note))
            .collect(),
    )
}

pub fn empty_binary() -> BinaryDocument {
    BinaryDocument::default()
}

pub fn hello_console() -> BinaryDocument {
    build(HELLO_CONSOLE)
}

pub fn counter_loop() -> BinaryDocument {
    build(COUNTER_LOOP)
}

pub fn pixel_gradient() -> BinaryDocument {
    build(PIXEL_GRADIENT)
}

pub fn interactive_echo() -> BinaryDocument {
    build(INTERACTIVE_ECHO)
}
