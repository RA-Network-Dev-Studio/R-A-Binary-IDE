use super::{
    EXIT_PROCESS, GET_LAST_ERROR, GET_STD_HANDLE, READ_CONSOLE_A, READ_FILE, WRITE_CONSOLE_A,
    WRITE_FILE,
};
use std::collections::BTreeMap;

struct Assembler {
    code: Vec<u8>,
    base: u32,
    labels: BTreeMap<&'static str, usize>,
    fixups: Vec<(usize, &'static str)>,
}
impl Assembler {
    fn new(base: u32) -> Self {
        Self {
            code: Vec::new(),
            base,
            labels: BTreeMap::new(),
            fixups: Vec::new(),
        }
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn label(&mut self, name: &'static str) {
        assert!(self.labels.insert(name, self.code.len()).is_none());
    }
    fn branch(&mut self, opcode: &[u8], name: &'static str) {
        self.emit(opcode);
        self.fixups.push((self.code.len(), name));
        self.emit(&[0; 4]);
    }
    fn jmp(&mut self, name: &'static str) {
        self.branch(&[0xE9], name);
    }
    fn je(&mut self, name: &'static str) {
        self.branch(&[0x0F, 0x84], name);
    }
    fn jne(&mut self, name: &'static str) {
        self.branch(&[0x0F, 0x85], name);
    }
    fn ja(&mut self, name: &'static str) {
        self.branch(&[0x0F, 0x87], name);
    }
    fn jae(&mut self, name: &'static str) {
        self.branch(&[0x0F, 0x83], name);
    }
    fn jc(&mut self, name: &'static str) {
        self.branch(&[0x0F, 0x82], name);
    }
    fn rip(&mut self, opcode: &[u8], target: u32) {
        self.emit(opcode);
        let next = i64::from(self.base) + self.code.len() as i64 + 4;
        self.emit(&((i64::from(target) - next) as i32).to_le_bytes());
    }
    fn call(&mut self, iat: u32, slot: usize) {
        self.rip(&[0xFF, 0x15], iat + 8 * slot as u32);
    }
    fn mov_ecx(&mut self, value: i32) {
        self.emit(&[0xB9]);
        self.emit(&value.to_le_bytes());
    }
    fn return_error(&mut self, value: i32) {
        self.emit(&[0x48, 0xC7, 0xC0]);
        self.emit(&value.to_le_bytes());
        self.jmp("finish");
    }
    fn xmm(&mut self, restore: bool, register: u8, displacement: u32) {
        // MOVDQU xmm, [rsp+disp] / MOVDQU [rsp+disp], xmm.
        self.emit(&[
            0xF3,
            0x0F,
            if restore { 0x6F } else { 0x7F },
            0x84 | (register << 3),
            0x24,
        ]);
        self.emit(&displacement.to_le_bytes());
    }
    fn args(&mut self) {
        self.emit(&[
            0x48, 0x8B, 0x4C, 0x24, 0x40, // rcx = handle
            0x48, 0x8B, 0x54, 0x24, 0x38, // rdx = buffer
            0x44, 0x8B, 0x44, 0x24, 0x30, // r8d = length
            0x4C, 0x8D, 0x4C, 0x24, 0x48, // r9 = &count
            0x48, 0xC7, 0x44, 0x24, 0x20, 0, 0, 0, 0, // fifth arg = NULL
            0xC7, 0x44, 0x24, 0x48, 0, 0, 0, 0, // count = 0
        ]);
    }
    fn finish(mut self) -> Vec<u8> {
        for (position, label) in self.fixups {
            let displacement = self.labels[label] as i64 - (position + 4) as i64;
            self.code[position..position + 4].copy_from_slice(&(displacement as i32).to_le_bytes());
        }
        self.code
    }
}

/// Linux-style syscall arguments use RAX, RDI, RSI, RDX. The dispatcher
/// preserves all general-purpose registers except RAX and the volatile XMM
/// registers, aligns the real stack and reserves Win64 shadow space.
pub(super) fn dispatcher(base: u32, iat: u32, data_rva: u32) -> Vec<u8> {
    let mut a = Assembler::new(base);
    a.emit(&[
        0x9C, // pushfq
        0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53, 0x55, // push rbp
        0x48, 0x89, 0xE5, // mov rbp,rsp
        0x48, 0x83, 0xE4, 0xF0, // and rsp,-16
        0x48, 0x81, 0xEC, 0xB0, 0, 0, 0,    // sub rsp,0xb0
        0xFC, // cld
    ]);
    for register in 0..6 {
        a.xmm(false, register, 0x50 + 16 * u32::from(register));
    }
    a.emit(&[0x48, 0x83, 0xF8, 60]);
    a.je("exit");
    a.emit(&[0x48, 0x83, 0xF8, 1]);
    a.je("write");
    a.emit(&[0x48, 0x85, 0xC0]);
    a.je("read");
    a.return_error(-38); // ENOSYS

    a.label("write");
    a.emit(&[0x48, 0x83, 0xFF, 1]);
    a.je("stdout");
    a.emit(&[0x48, 0x83, 0xFF, 2]);
    a.jne("bad_fd");
    a.mov_ecx(-12);
    a.jmp("write_mode");
    a.label("stdout");
    a.mov_ecx(-11);
    a.label("write_mode");
    a.emit(&[0xC7, 0x44, 0x24, 0x4C, 1, 0, 0, 0]);
    a.jmp("buffer");
    a.label("read");
    a.emit(&[0x48, 0x85, 0xFF]);
    a.jne("bad_fd");
    a.mov_ecx(-10);
    a.emit(&[0xC7, 0x44, 0x24, 0x4C, 0, 0, 0, 0]);

    a.label("buffer");
    a.emit(&[0x48, 0x85, 0xD2]);
    a.je("zero");
    a.emit(&[
        0x48, 0x89, 0xD0, // rax = count
        0x48, 0xC1, 0xE8, 32, // rax >>= 32, reject > DWORD
    ]);
    a.jne("bad_buffer");
    a.emit(&[0x48, 0x89, 0x54, 0x24, 0x30]); // save count
    a.emit(&[0x48, 0x81, 0xFE, 0, 0, 1, 0]); // cmp rsi,0x10000
    a.jae("native_buffer");
    a.emit(&[0x48, 0x89, 0xF0, 0x48, 0x01, 0xD0]); // rax = offset + count
    a.jc("bad_buffer");
    a.emit(&[0x48, 0x3D, 0, 0, 1, 0]);
    a.ja("bad_buffer");
    a.rip(&[0x4C, 0x8D, 0x15], data_rva); // lea r10,[rip+data]
    a.emit(&[0x49, 0x01, 0xF2, 0x4C, 0x89, 0x54, 0x24, 0x38]); // add r10,rsi; save buffer
    a.jmp("handle");
    a.label("native_buffer");
    a.emit(&[0x48, 0x89, 0x74, 0x24, 0x38]); // save native RSI
    a.label("handle");
    a.call(iat, GET_STD_HANDLE);
    a.emit(&[0x48, 0x85, 0xC0]);
    a.je("bad_fd");
    a.emit(&[0x48, 0x83, 0xF8, 0xFF]);
    a.je("bad_fd");
    a.emit(&[0x48, 0x89, 0x44, 0x24, 0x40]); // save handle
    a.emit(&[0x83, 0x7C, 0x24, 0x4C, 0]);
    a.je("read_console");

    a.args();
    a.call(iat, WRITE_CONSOLE_A);
    a.emit(&[0x85, 0xC0]);
    a.jne("result");
    a.args();
    a.call(iat, WRITE_FILE); // redirected stdout/stderr
    a.emit(&[0x85, 0xC0]);
    a.jne("result");
    a.jmp("io_error");

    a.label("read_console");
    a.args();
    a.call(iat, READ_CONSOLE_A);
    a.emit(&[0x85, 0xC0]);
    a.jne("result");
    a.args();
    a.call(iat, READ_FILE); // redirected stdin
    a.emit(&[0x85, 0xC0]);
    a.jne("result");
    a.call(iat, GET_LAST_ERROR);
    a.emit(&[0x83, 0xF8, 109]);
    a.je("zero"); // ERROR_BROKEN_PIPE
    a.emit(&[0x83, 0xF8, 38]);
    a.je("zero"); // ERROR_HANDLE_EOF
    a.jmp("io_error");

    a.label("result");
    a.emit(&[0x8B, 0x44, 0x24, 0x48]);
    a.jmp("finish");
    a.label("zero");
    a.emit(&[0x31, 0xC0]);
    a.jmp("finish");
    a.label("bad_fd");
    a.return_error(-9);
    a.label("bad_buffer");
    a.return_error(-14);
    a.label("io_error");
    a.return_error(-5);
    a.label("exit");
    a.emit(&[0x89, 0xF9]); // mov ecx,edi
    a.call(iat, EXIT_PROCESS);
    a.emit(&[0xCC]);
    a.label("finish");
    for register in 0..6 {
        a.xmm(true, register, 0x50 + 16 * u32::from(register));
    }
    a.emit(&[
        0x48, 0x89, 0xEC, // mov rsp,rbp
        0x5D, 0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58, 0x5A, 0x59, 0x9D,
        0xC3, // popfq; ret
    ]);
    a.finish()
}
