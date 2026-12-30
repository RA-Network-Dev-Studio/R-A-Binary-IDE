//! One-click x86-64 building blocks. Each one except Clean Exit falls through
//! to whatever follows it, so they can be stacked.

use super::{BinaryDocument, BinaryLine, EditorValidationError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinarySnippet {
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    /// One instruction (or data item) per editor line.
    pub bit_lines: Vec<&'static str>,
}

impl BinarySnippet {
    pub fn byte_len(&self) -> usize {
        self.bit_lines.iter().map(|bits| bits.len() / 8).sum()
    }

    /// Inserts the snippet at the cursor line (see `BinaryDocument::insert_lines`).
    pub fn insert_into(&self, document: &mut BinaryDocument) -> Result<(), EditorValidationError> {
        let mut lines = Vec::with_capacity(self.bit_lines.len());
        for (index, bits) in self.bit_lines.iter().enumerate() {
            let note = if index == 0 { self.name } else { "" };
            let line = BinaryLine::from_bits(bits, note)
                .map_err(EditorValidationError::InvalidCharacter)?;
            lines.push(line);
        }
        document.insert_lines(lines)
    }
}

/// The library, in the order the drawer lists it.
pub fn library() -> Vec<BinarySnippet> {
    vec![
        BinarySnippet {
            name: "Print String (sys_write)",
            category: "I/O",
            description: "Writes \"HI\" to stdout: RAX=1, RDI=1, RSI/RDX, SYSCALL. The text sits inline and is jumped over.",
            bit_lines: vec![
                "1011100000000001000000000000000000000000", // mov eax, 1
                "1011111100000001000000000000000000000000", // mov edi, 1
                "01001000100011010011010100001001000000000000000000000000", // lea rsi, [rip+9]
                "1011101000000011000000000000000000000000", // mov edx, 3
                "0000111100000101", // syscall
                "1110101100000011", // jmp +3
                "010010000100100100001010", // db "HI", 10
            ],
        },
        BinarySnippet {
            name: "Read Stdin Input (sys_read)",
            category: "I/O",
            description: "Reads up to 64 keyboard bytes into RAM at 0x2000. RAX returns the length.",
            bit_lines: vec![
                "0011000111000000", // xor eax, eax
                "0011000111111111", // xor edi, edi
                "1011111000000000001000000000000000000000", // mov esi, 0x2000
                "1011101001000000000000000000000000000000", // mov edx, 64
                "0000111100000101", // syscall
            ],
        },
        BinarySnippet {
            name: "Countdown Loop (RCX)",
            category: "Control flow",
            description: "RCX counts from 10 down to 0 with DEC and a backward JNZ.",
            bit_lines: vec![
                "1011100100001010000000000000000000000000", // mov ecx, 10
                "010010001111111111001001", // dec rcx
                "0111010111111011", // jnz -5
            ],
        },
        BinarySnippet {
            name: "Plot VRAM Pixel (INT 0x10)",
            category: "Graphics",
            description: "Plots at CX=32, DX=32. Color is EBX (red) in RGBA mode, AL (15) in indexed mode.",
            bit_lines: vec![
                "1011101111111111000000000000000011111111", // mov ebx, 0xFF0000FF
                "1011100000001111000011000000000000000000", // mov eax, 0x0C0F
                "1011100100100000000000000000000000000000", // mov ecx, 32
                "1011101000100000000000000000000000000000", // mov edx, 32
                "1100110100010000", // int 0x10
            ],
        },
        BinarySnippet {
            name: "Function Call & Return",
            category: "Control flow",
            description: "CALLs a function with a standard RBP frame, then skips over its body.",
            bit_lines: vec![
                "1110100000000010000000000000000000000000", // call +2
                "1110101100000110", // jmp +6
                "01010101", // push rbp
                "010010001000100111100101", // mov rbp, rsp
                "01011101", // pop rbp
                "11000011", // ret
            ],
        },
        BinarySnippet {
            name: "Clean Exit (sys_exit)",
            category: "Process",
            description: "MOV RAX, 60; XOR RDI, RDI; SYSCALL. Ends the program with code 0.",
            bit_lines: vec![
                "01001000110001111100000000111100000000000000000000000000", // mov rax, 60
                "010010000011000111111111", // xor rdi, rdi
                "0000111100000101", // syscall
            ],
        },
    ]
}
