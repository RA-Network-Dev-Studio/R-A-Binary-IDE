//! From-scratch PE32+ console builder with instruction-aware syscall translation.
mod dispatcher;
mod translation;

pub(crate) use translation::reachable_instructions;
pub use translation::{translate_syscalls_for_windows, WindowsTranslation};

#[derive(Debug, thiserror::Error)]
pub enum TranslationError {
    #[error("program has {0} bytes; virtual RAM is limited to 64 KiB")]
    ProgramTooLarge(usize),
    #[error("invalid or truncated instruction at byte {0:#x}")]
    InvalidInstruction(usize),
    #[error("overlapping instructions at byte {0:#x}")]
    OverlappingInstruction(usize),
    #[error("relative branch at byte {0:#x} points outside the program")]
    InvalidBranch(usize),
    #[error("RIP-relative operand at byte {0:#x} points outside virtual RAM")]
    InvalidMemory(usize),
    #[error("relocated displacement at byte {0:#x} is out of range")]
    Displacement(usize),
}

pub const VM_RAM_SIZE: u32 = 0x10000;
pub const IMAGE_BASE: u64 = 0x1_4000_0000;
pub const SECTION_ALIGNMENT: u32 = 0x1000;
pub const FILE_ALIGNMENT: u32 = 0x200;
pub const ENTRY_RVA: u32 = 0x1000;
/// Offset of the user's machine code inside `.text`.
pub const USER_CODE_OFFSET: usize = 0x100;
/// Offset of the `PE\0\0` signature in the file.
pub const PE_OFFSET: usize = 0x80;

const HEADERS_SIZE: u32 = 0x200;
const OPTIONAL_HEADER_SIZE: u16 = 240;

const DLL_NAME: &str = "KERNEL32.dll";
/// Imported functions, in IAT order.
const IMPORTS: [&str; 7] = [
    "ExitProcess",
    "GetStdHandle",
    "WriteConsoleA",
    "ReadConsoleA",
    "WriteFile",
    "ReadFile",
    "GetLastError",
];
const EXIT_PROCESS: usize = 0;
const GET_STD_HANDLE: usize = 1;
const WRITE_CONSOLE_A: usize = 2;
const READ_CONSOLE_A: usize = 3;
const WRITE_FILE: usize = 4;
const READ_FILE: usize = 5;
const GET_LAST_ERROR: usize = 6;

/// `.idata` offsets: two 20-byte descriptors, then the lookup and address
/// tables (one 8-byte entry per import and a terminator each), then the names.
const DESCRIPTORS_SIZE: u32 = 40;
const THUNKS_SIZE: u32 = (IMPORTS.len() as u32 + 1) * 8;
const ILT_OFFSET: u32 = DESCRIPTORS_SIZE;
const IAT_OFFSET: u32 = ILT_OFFSET + THUNKS_SIZE;
const NAMES_OFFSET: u32 = IAT_OFFSET + THUNKS_SIZE;

fn align(value: u32, to: u32) -> u32 {
    value.div_ceil(to) * to
}

/// Builds a console executable that runs `machine_code`, prints the final RAX
/// (when stdout is a console) and exits with its low 32 bits.
///
/// The code is entered by CALL with the general registers zeroed, as in the
/// virtual machine, so a top-level RET or running off the end both return.
pub fn build_windows_pe64_exe(machine_code: &[u8]) -> Result<Vec<u8>, TranslationError> {
    try_build_windows_pe64_exe(machine_code)
}

pub fn try_build_windows_pe64_exe(machine_code: &[u8]) -> Result<Vec<u8>, TranslationError> {
    let translated_len = translation::translated_size(machine_code)?;
    let dispatcher_offset = align((USER_CODE_OFFSET + translated_len + 1) as u32, 16);
    let dispatcher_rva = ENTRY_RVA + dispatcher_offset;
    let stub_len = dispatcher::dispatcher(dispatcher_rva, 0, 0).len() as u32;
    let text_size = dispatcher_offset + stub_len;
    let idata_rva = ENTRY_RVA + align(text_size, SECTION_ALIGNMENT);
    let idata = import_section(idata_rva);
    let idata_size = idata.len() as u32;
    let data_rva = idata_rva + align(idata_size, SECTION_ALIGNMENT);
    let translated = translate_syscalls_for_windows(
        machine_code,
        ENTRY_RVA + USER_CODE_OFFSET as u32,
        dispatcher_rva,
        data_rva,
    )?;
    let mut text = trampoline(idata_rva + IAT_OFFSET);
    assert!(
        text.len() <= USER_CODE_OFFSET,
        "entry trampoline overlaps code"
    );
    text.resize(USER_CODE_OFFSET, 0xCC);
    text.extend_from_slice(&translated.bytes);
    text.push(0xC3);
    text.resize(dispatcher_offset as usize, 0xCC);
    text.extend_from_slice(&dispatcher::dispatcher(
        dispatcher_rva,
        idata_rva + IAT_OFFSET,
        data_rva,
    ));
    debug_assert_eq!(text.len(), text_size as usize);

    let text_raw = align(text_size, FILE_ALIGNMENT);
    let idata_raw = align(idata_size, FILE_ALIGNMENT);
    let data_raw = align(machine_code.len() as u32, FILE_ALIGNMENT);
    let image_size = data_rva + VM_RAM_SIZE;
    let mut out = Image(Vec::with_capacity(
        (HEADERS_SIZE + text_raw + idata_raw + data_raw) as usize,
    ));

    // DOS header: only e_magic and e_lfanew matter to Windows.
    out.u16(0x5A4D);
    out.u16(0x0090); // bytes on the last page
    out.u16(3); // pages
    out.u16(0); // relocations
    out.u16(4); // header paragraphs
    out.pad_to(0x3C);
    out.u32(PE_OFFSET as u32);
    // DOS stub: print the message and exit with status 1.
    out.bytes(&[
        0x0E, 0x1F, 0xBA, 0x0E, 0x00, 0xB4, 0x09, 0xCD, 0x21, 0xB8, 0x01, 0x4C, 0xCD, 0x21,
    ]);
    out.bytes(b"This program cannot be run in DOS mode.\r\r\n$");
    out.pad_to(PE_OFFSET);

    // PE signature and COFF file header.
    out.bytes(b"PE\0\0");
    out.u16(0x8664); // AMD64
    out.u16(3); // sections
    out.u32(0); // timestamp: zero keeps builds reproducible
    out.u32(0); // symbol table
    out.u32(0); // symbol count
    out.u16(OPTIONAL_HEADER_SIZE);
    out.u16(0x0022); // executable image, large address aware

    // Optional header (PE32+).
    out.u16(0x020B);
    out.bytes(&[14, 0]); // linker version
    out.u32(text_raw);
    out.u32(idata_raw + data_raw);
    out.u32(VM_RAM_SIZE - data_raw); // uninitialised data
    out.u32(ENTRY_RVA);
    out.u32(ENTRY_RVA); // base of code
    out.u64(IMAGE_BASE);
    out.u32(SECTION_ALIGNMENT);
    out.u32(FILE_ALIGNMENT);
    out.u16(6); // OS version 6.0
    out.u16(0);
    out.u16(0); // image version
    out.u16(0);
    out.u16(6); // subsystem version 6.0
    out.u16(0);
    out.u32(0); // Win32 version
    out.u32(image_size);
    out.u32(HEADERS_SIZE);
    out.u32(0); // checksum: not required for user-mode images
    out.u16(3); // Windows console
    out.u16(0x8100); // NX compatible, terminal server aware
    out.u64(0x10_0000); // stack reserve
    out.u64(0x1_0000); // stack commit
    out.u64(0x10_0000); // heap reserve
    out.u64(0x1000); // heap commit
    out.u32(0); // loader flags
    out.u32(16); // data directories
    for index in 0..16 {
        let (rva, size) = match index {
            1 => (idata_rva, DESCRIPTORS_SIZE),
            12 => (idata_rva + IAT_OFFSET, THUNKS_SIZE),
            _ => (0, 0),
        };
        out.u32(rva);
        out.u32(size);
    }

    out.section(
        b".text\0\0\0",
        text_size,
        ENTRY_RVA,
        text_raw,
        HEADERS_SIZE,
        0x6000_0020, // code, execute, read
    );
    out.section(
        b".idata\0\0",
        idata_size,
        idata_rva,
        idata_raw,
        HEADERS_SIZE + text_raw,
        0xC000_0040, // initialised data, read, write
    );

    out.section(
        b".data\0\0\0",
        VM_RAM_SIZE,
        data_rva,
        data_raw,
        if data_raw == 0 {
            0
        } else {
            HEADERS_SIZE + text_raw + idata_raw
        },
        0xC000_0040,
    );
    out.pad_to(HEADERS_SIZE as usize);
    out.bytes(&text);
    out.pad_to((HEADERS_SIZE + text_raw) as usize);
    out.bytes(&idata);
    out.pad_to((HEADERS_SIZE + text_raw + idata_raw) as usize);
    out.bytes(machine_code);
    out.pad_to((HEADERS_SIZE + text_raw + idata_raw + data_raw) as usize);
    Ok(out.0)
}

/// Little-endian byte sink.
struct Image(Vec<u8>);

impl Image {
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn pad_to(&mut self, length: usize) {
        debug_assert!(self.0.len() <= length);
        self.0.resize(length, 0);
    }

    fn section(
        &mut self,
        name: &[u8; 8],
        virtual_size: u32,
        rva: u32,
        raw_size: u32,
        raw_offset: u32,
        characteristics: u32,
    ) {
        self.bytes(name);
        self.u32(virtual_size);
        self.u32(rva);
        self.u32(raw_size);
        self.u32(raw_offset);
        self.u32(0); // relocations
        self.u32(0); // line numbers
        self.u32(0); // relocation and line number counts
        self.u32(characteristics);
    }
}

fn import_section(rva: u32) -> Vec<u8> {
    // Hint/name entries and the DLL name, each starting on an even offset.
    let mut names = Vec::new();
    let mut entry_rvas = Vec::new();
    for function in IMPORTS {
        entry_rvas.push(rva + NAMES_OFFSET + names.len() as u32);
        names.extend_from_slice(&[0, 0]); // hint: the loader searches by name
        names.extend_from_slice(function.as_bytes());
        names.push(0);
        if names.len() % 2 != 0 {
            names.push(0);
        }
    }
    let dll_name_rva = rva + NAMES_OFFSET + names.len() as u32;
    names.extend_from_slice(DLL_NAME.as_bytes());
    names.push(0);

    let mut out = Image(Vec::new());
    out.u32(rva + ILT_OFFSET);
    out.u32(0); // timestamp
    out.u32(0); // forwarder chain
    out.u32(dll_name_rva);
    out.u32(rva + IAT_OFFSET);
    out.pad_to(DESCRIPTORS_SIZE as usize); // null descriptor
                                           // The lookup table and the address table start out identical.
    for _ in 0..2 {
        for &entry in &entry_rvas {
            out.u64(u64::from(entry));
        }
        out.u64(0);
    }
    out.bytes(&names);
    out.0
}

/// The entry stub. `iat_rva` is where the loader writes the function pointers.
fn trampoline(iat_rva: u32) -> Vec<u8> {
    let mut code = Vec::new();
    // CALL qword [rip+rel32] through the given import slot.
    let call_import = |code: &mut Vec<u8>, slot: usize| {
        code.extend_from_slice(&[0xFF, 0x15]);
        let next = ENTRY_RVA + code.len() as u32 + 4;
        let target = iat_rva + 8 * slot as u32;
        code.extend_from_slice(&(target - next).to_le_bytes());
    };

    code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x28]); // sub rsp, 0x28
                                                       // Zero every general register but RSP: the VM starts that way.
    code.extend_from_slice(&[
        0x31, 0xC0, 0x31, 0xDB, 0x31, 0xC9, 0x31, 0xD2, // eax ebx ecx edx
        0x31, 0xF6, 0x31, 0xFF, 0x31, 0xED, // esi edi ebp
        0x45, 0x31, 0xC0, 0x45, 0x31, 0xC9, 0x45, 0x31, 0xD2, 0x45, 0x31, 0xDB, // r8-r11
        0x45, 0x31, 0xE4, 0x45, 0x31, 0xED, 0x45, 0x31, 0xF6, 0x45, 0x31, 0xFF, // r12-r15
    ]);
    code.push(0xE8); // call user code
    let next = code.len() + 4;
    code.extend_from_slice(&((USER_CODE_OFFSET - next) as u32).to_le_bytes());

    // Format "RAX=0x................\r\n" at [rsp+0x30].
    code.extend_from_slice(&[
        0x48, 0x89, 0xC3, // mov rbx, rax
        0xFC, // cld
        0x48, 0x83, 0xE4, 0xF0, // and rsp, -16
        0x48, 0x83, 0xEC, 0x70, // sub rsp, 0x70
        0xC7, 0x44, 0x24, 0x30, b'R', b'A', b'X', b'=', // mov dword [rsp+0x30]
        0x66, 0xC7, 0x44, 0x24, 0x34, b'0', b'x', // mov word [rsp+0x34]
        0x48, 0x8D, 0x7C, 0x24, 0x36, // lea rdi, [rsp+0x36]
        0xB9, 0x10, 0x00, 0x00, 0x00, // mov ecx, 16
    ]);
    let digit_loop = code.len();
    code.extend_from_slice(&[
        0x48, 0xC1, 0xC3, 0x04, // rol rbx, 4
        0x89, 0xD8, // mov eax, ebx
        0x83, 0xE0, 0x0F, // and eax, 15
        0x3C, 0x0A, // cmp al, 10
        0x72, 0x02, // jb +2
        0x04, 0x07, // add al, 7
        0x04, 0x30, // add al, '0'
        0x88, 0x07, // mov [rdi], al
        0x48, 0xFF, 0xC7, // inc rdi
        0xFF, 0xC9, // dec ecx
        0x75, // jnz digit_loop
    ]);
    let back = digit_loop as isize - (code.len() as isize + 1);
    code.push(back as i8 as u8);
    code.extend_from_slice(&[0x66, 0xC7, 0x07, b'\r', b'\n']); // mov word [rdi]

    code.extend_from_slice(&[0xB9, 0xF5, 0xFF, 0xFF, 0xFF]); // mov ecx, STD_OUTPUT_HANDLE
    call_import(&mut code, GET_STD_HANDLE);
    code.extend_from_slice(&[
        0x48, 0x89, 0xC1, // mov rcx, rax
        0x48, 0x8D, 0x54, 0x24, 0x30, // lea rdx, [rsp+0x30]
        0x41, 0xB8, 0x18, 0x00, 0x00, 0x00, // mov r8d, 24
        0x4C, 0x8D, 0x4C, 0x24, 0x28, // lea r9, [rsp+0x28]
        0x48, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00, // mov qword [rsp+0x20], 0
    ]);
    call_import(&mut code, WRITE_CONSOLE_A);
    code.extend_from_slice(&[0x89, 0xD9]); // mov ecx, ebx
    call_import(&mut code, EXIT_PROCESS);
    code.push(0xCC); // ExitProcess does not return
    code
}
