//! Exporters and source files: raw `.bin`, Windows `.exe` and the `.bs64`
//! binary source format. Nothing in this module depends on GPUI.
//!
//! A `.bs64` (or `.bin.txt`) file holds one editor line per text line:
//!
//! ```text
//! # binary-ide source v1
//! 10110000 00000111 ; mov al, 7
//! *11110100
//! ```
//!
//! `*` marks a breakpoint, text after `;` is the line's annotation and lines
//! starting with `#` are comments. An empty text line is an empty editor line.

pub mod pe64;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::cpu::disassembler::Mnemonic;
use crate::editor::{BinaryDocument, BinaryLine};

const SOURCE_HEADER: &str = "# binary-ide source v1";
/// Far above anything the 32 KiB code region can hold.
const MAX_SOURCE_BYTES: u64 = 1 << 20;

#[derive(Debug)]
pub enum ExportError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// A source line holds something other than bits.
    BadSource {
        line: usize,
        found: char,
    },
    SourceTooLarge {
        size: u64,
    },
    Translation(pe64::TranslationError),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::BadSource { line, found } => {
                write!(f, "source line {line}: expected 0 or 1, found {found:?}")
            }
            Self::Translation(error) => error.fmt(f),
            Self::SourceTooLarge { size } => {
                write!(f, "source file is too large ({size} bytes)")
            }
        }
    }
}

impl std::error::Error for ExportError {}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ExportError + '_ {
    move |source| ExportError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Writes through a temporary file, so a failure cannot truncate an earlier
/// good copy. Creates the parent directory.
fn write_file(path: &Path, contents: &[u8]) -> Result<(), ExportError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            io_error(path)(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid export filename",
            ))
        })?;
    crate::auth::write_local_file(parent, name, contents)
        .map_err(|error| io_error(path)(io::Error::other(error)))
}

/// Writes the machine code bytes and nothing else.
pub fn export_raw_bin(path: &Path, machine_code: &[u8]) -> Result<(), ExportError> {
    write_file(path, machine_code)
}

/// Writes a PE32+ executable around the code. Returns the file size.
pub fn export_windows_exe(path: &Path, machine_code: &[u8]) -> Result<usize, ExportError> {
    let image = pe64::try_build_windows_pe64_exe(machine_code).map_err(ExportError::Translation)?;
    write_file(path, &image)?;
    Ok(image.len())
}

pub fn format_binary_source(document: &BinaryDocument) -> String {
    let mut text = format!("{SOURCE_HEADER}\n");
    for (index, line) in document.lines().iter().enumerate() {
        if document.has_breakpoint(index) {
            text.push('*');
        }
        text.push_str(&line.grouped_bits());
        if !line.annotation.is_empty() {
            text.push_str(" ; ");
            text.push_str(&line.annotation);
        }
        text.push('\n');
    }
    text
}

pub fn parse_binary_source(text: &str) -> Result<BinaryDocument, ExportError> {
    // Some Windows editors add a byte order mark.
    if text.len() as u64 > MAX_SOURCE_BYTES {
        return Err(ExportError::SourceTooLarge {
            size: text.len() as u64,
        });
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = Vec::new();
    let mut breakpoints = Vec::new();
    let mut bits = 0usize;
    for (number, raw) in text.lines().enumerate() {
        if raw.starts_with('#') {
            continue;
        }
        let (code, annotation) = match raw.split_once(';') {
            Some((code, note)) => (code, note.strip_prefix(' ').unwrap_or(note)),
            None => (raw, ""),
        };
        let code = code.trim_start();
        let (marked, code) = match code.strip_prefix('*') {
            Some(rest) => (true, rest),
            None => (false, code),
        };
        let line =
            BinaryLine::from_bits(code, annotation).map_err(|found| ExportError::BadSource {
                line: number + 1,
                found,
            })?;
        bits = bits.saturating_add(line.bits().len());
        if bits > crate::editor::document::MAX_DOCUMENT_BITS
            || lines.len() >= crate::editor::document::MAX_DOCUMENT_LINES
        {
            return Err(ExportError::SourceTooLarge {
                size: text.len() as u64,
            });
        }
        if marked {
            breakpoints.push(lines.len());
        }
        lines.push(line);
    }
    let mut document = BinaryDocument::from_lines(lines);
    for line in breakpoints {
        document.toggle_breakpoint(line);
    }
    Ok(document)
}

pub fn save_binary_source(path: &Path, document: &BinaryDocument) -> Result<(), ExportError> {
    write_file(path, format_binary_source(document).as_bytes())
}

pub fn load_binary_source(path: &Path) -> Result<BinaryDocument, ExportError> {
    let size = fs::metadata(path).map_err(io_error(path))?.len();
    if size > MAX_SOURCE_BYTES {
        return Err(ExportError::SourceTooLarge { size });
    }
    let bytes =
        crate::security::read_bounded(path, MAX_SOURCE_BYTES as usize).map_err(io_error(path))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| io_error(path)(io::Error::new(io::ErrorKind::InvalidData, error)))?;
    parse_binary_source(text)
}

/// Reachable VM-only instructions that cannot run in a native Windows process.
pub fn windows_incompatibilities(document: &BinaryDocument) -> Vec<(&'static str, usize)> {
    let lines = document.parsed_lines();
    let mut found = Vec::new();
    for instruction in pe64::reachable_instructions(&document.complete_program()) {
        let problem = match instruction.mnemonic {
            Mnemonic::Int => "INT (BIOS/DOS services are virtual-machine only)",
            Mnemonic::Hlt => "HLT (privileged; end native code with RET or sys_exit)",
            _ => continue,
        };
        if !found.iter().any(|(seen, _)| *seen == problem) {
            let line = lines
                .iter()
                .position(|line| {
                    instruction.address as usize >= line.offset_bytes
                        && (instruction.address as usize) < line.offset_bytes + line.bytes.len()
                })
                .unwrap_or(0);
            found.push((problem, line + 1));
        }
    }
    found
}
