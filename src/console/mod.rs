//! The built-in terminal's model: ANSI parsing, scrollback and line input.
//! Nothing in this module depends on GPUI.

pub mod terminal;

#[cfg(test)]
mod tests;

pub use terminal::{AnsiColor, AnsiStyle, StyledSegment, Terminal};

/// Longest line that can be typed at the STDIN prompt, in characters.
const MAX_INPUT_CHARS: usize = 1024;

/// The line being typed. Bytes already submitted but not yet read by the
/// program are queued in the emulator.
#[derive(Debug, Default)]
pub struct StdinBuffer {
    line: String,
}

impl StdinBuffer {
    pub fn text(&self) -> &str {
        &self.line
    }

    pub fn push(&mut self, c: char) {
        if !c.is_control() || c == '\t' {
            if self.line.chars().count() < MAX_INPUT_CHARS {
                self.line.push(c);
            }
        }
    }

    pub fn backspace(&mut self) {
        self.line.pop();
    }

    pub fn clear(&mut self) {
        self.line.clear();
    }

    /// Empties the buffer and returns what was typed, ending in a newline.
    pub fn take_line(&mut self) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.line).into_bytes();
        bytes.push(b'\n');
        bytes
    }
}
