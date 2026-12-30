use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
pub const MAX_LOG_BYTES: usize = 8192;

/// Bound reads even if the file changes between metadata and the read itself.
pub fn read_bounded(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || crate::release::is_link(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular file",
        ));
    }
    if metadata.len() > limit as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File exceeds size limit",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File exceeds size limit",
        ));
    }
    Ok(bytes)
}

pub fn forbidden_url_text(value: &str) -> bool {
    value.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '&' | '|' | ';' | '`' | '$' | '\\' | '<' | '>'
            )
    })
}

pub fn safe_credential(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && value.is_ascii() && !forbidden_url_text(value)
}

pub fn bounded_log(mut text: String, secrets: &[&str]) -> String {
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret, "[REDACTED]");
    }
    // Prevent untrusted messages from hiding or forging lines via controls.
    text = text
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    if text.len() > MAX_LOG_BYTES {
        let mut end = MAX_LOG_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}
