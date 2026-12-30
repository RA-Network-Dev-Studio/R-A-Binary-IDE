//! The binary document and its editing engine.
//!
//! Each line stores raw '0' / '1' characters only, so a bit column is also a
//! byte index into the line's string. Grouping into bytes is purely visual.

use std::collections::HashSet;
use std::fmt;

/// Number of bits in a byte, as used for grouping and validation.
pub const BYTE_BITS: usize = 8;
pub const MAX_DOCUMENT_BITS: usize = 0x10000 * BYTE_BITS;
pub const MAX_DOCUMENT_LINES: usize = 50_000;
pub const MAX_PASTE_BYTES: usize = MAX_DOCUMENT_BITS * 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorValidationError {
    InvalidCharacter(char),
    SizeLimit,
    IncompleteByte { line: usize, missing_bits: usize },
}

impl fmt::Display for EditorValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SizeLimit => write!(f, "Binary editor size limit exceeded"),
            Self::InvalidCharacter(c) => write!(
                f,
                "Invalid character {c:?}: Binary editor accepts only 0 and 1"
            ),
            Self::IncompleteByte { line, missing_bits } => write!(
                f,
                "Line {} is incomplete: need {missing_bits} more bit(s)",
                line + 1
            ),
        }
    }
}

impl std::error::Error for EditorValidationError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStatus {
    /// No bits. Ignored when the document is assembled.
    Empty,
    Complete,
    IncompleteByte {
        missing_bits: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BinaryLine {
    bits: String,
    pub annotation: String,
}

impl BinaryLine {
    pub fn from_bytes(bytes: &[u8], annotation: impl Into<String>) -> Self {
        Self {
            bits: bytes.iter().map(|byte| format!("{byte:08b}")).collect(),
            annotation: annotation.into(),
        }
    }

    /// Parses '0' / '1' text; whitespace and underscores only group it. Fails
    /// with the first other character.
    pub fn from_bits(text: &str, annotation: impl Into<String>) -> Result<Self, char> {
        if text.len() > MAX_PASTE_BYTES {
            return Err('\0');
        }
        let mut bits = String::with_capacity(text.len().min(MAX_DOCUMENT_BITS));
        for c in text
            .chars()
            .filter(|c| !matches!(*c, ' ' | '\t' | '\r' | '\n' | '_'))
        {
            match c {
                '0' | '1' if bits.len() < MAX_DOCUMENT_BITS => bits.push(c),
                '0' | '1' => return Err('\0'),
                other => return Err(other),
            }
        }
        Ok(Self {
            bits,
            annotation: annotation.into(),
        })
    }

    pub fn bits(&self) -> &str {
        &self.bits
    }

    /// The bits split into space-separated bytes.
    pub fn grouped_bits(&self) -> String {
        let mut grouped = String::with_capacity(self.bits.len() + self.bits.len() / BYTE_BITS);
        for (index, bit) in self.bits.chars().enumerate() {
            if index > 0 && index % BYTE_BITS == 0 {
                grouped.push(' ');
            }
            grouped.push(bit);
        }
        grouped
    }

    pub fn status(&self) -> LineStatus {
        match (self.bits.len(), self.bits.len() % BYTE_BITS) {
            (0, _) => LineStatus::Empty,
            (_, 0) => LineStatus::Complete,
            (_, rest) => LineStatus::IncompleteByte {
                missing_bits: BYTE_BITS - rest,
            },
        }
    }

    /// The complete bytes on this line. Trailing partial bits are not included.
    fn complete_bytes(&self) -> Vec<u8> {
        self.bits
            .as_bytes()
            .chunks_exact(BYTE_BITS)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(0, |byte, &bit| (byte << 1) | u8::from(bit == b'1'))
            })
            .collect()
    }
}

/// A line as seen by the views and the future emulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedLine {
    /// Address: the total size of all preceding complete lines.
    pub offset_bytes: usize,
    pub status: LineStatus,
    pub bytes: Vec<u8>,
}

impl ParsedLine {
    /// Uppercase, space-separated hex such as `48 89 E5`.
    pub fn hex(&self) -> String {
        self.bytes
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Invariants: there is always at least one line, the cursor is always inside
/// the document, and line-indexed state follows its line across edits.
#[derive(Clone, Debug)]
pub struct BinaryDocument {
    lines: Vec<BinaryLine>,
    cursor_line: usize,
    cursor_bit_col: usize,
    pub active_exec_line: Option<usize>,
    breakpoints: HashSet<usize>,
}

impl Default for BinaryDocument {
    fn default() -> Self {
        Self::from_lines(Vec::new())
    }
}

impl BinaryDocument {
    pub fn from_lines(mut lines: Vec<BinaryLine>) -> Self {
        if lines.is_empty() {
            lines.push(BinaryLine::default());
        }
        Self {
            lines,
            cursor_line: 0,
            cursor_bit_col: 0,
            active_exec_line: None,
            breakpoints: HashSet::new(),
        }
    }

    pub fn lines(&self) -> &[BinaryLine] {
        &self.lines
    }

    pub fn cursor_line(&self) -> usize {
        self.cursor_line
    }

    pub fn cursor_bit_col(&self) -> usize {
        self.cursor_bit_col
    }

    fn line_len(&self, line: usize) -> usize {
        self.lines[line].bits.len()
    }

    // ----- parsing -----

    pub fn parsed_lines(&self) -> Vec<ParsedLine> {
        let mut offset_bytes = 0;
        self.lines
            .iter()
            .map(|line| {
                let status = line.status();
                let parsed = ParsedLine {
                    offset_bytes,
                    status,
                    bytes: line.complete_bytes(),
                };
                if status == LineStatus::Complete {
                    offset_bytes += parsed.bytes.len();
                }
                parsed
            })
            .collect()
    }

    /// Bytes of every complete line, skipping empty and incomplete ones.
    pub fn complete_program(&self) -> Vec<u8> {
        self.lines
            .iter()
            .filter(|line| line.status() == LineStatus::Complete)
            .flat_map(BinaryLine::complete_bytes)
            .collect()
    }

    /// The whole document as machine code. Fails on the first incomplete line.
    pub fn to_machine_bytes(&self) -> Result<Vec<u8>, EditorValidationError> {
        for (line, content) in self.lines.iter().enumerate() {
            if let LineStatus::IncompleteByte { missing_bits } = content.status() {
                return Err(EditorValidationError::IncompleteByte { line, missing_bits });
            }
        }
        Ok(self.complete_program())
    }

    /// The first line at or after `from` that holds at least one whole byte.
    #[allow(dead_code)]
    pub fn next_executable_line(&self, from: usize) -> Option<usize> {
        (from..self.lines.len()).find(|&i| self.lines[i].status() == LineStatus::Complete)
    }

    // ----- editing -----

    pub fn insert_char(&mut self, c: char) -> Result<(), EditorValidationError> {
        if !matches!(c, '0' | '1') {
            return Err(EditorValidationError::InvalidCharacter(c));
        }
        if self.lines.iter().map(|line| line.bits.len()).sum::<usize>() >= MAX_DOCUMENT_BITS {
            return Err(EditorValidationError::SizeLimit);
        }
        self.lines[self.cursor_line]
            .bits
            .insert(self.cursor_bit_col, c);
        self.cursor_bit_col += 1;
        Ok(())
    }

    /// Inserts pasted bits at the cursor. Whitespace (including newlines) and
    /// underscores are dropped. Nothing is inserted if anything else is invalid.
    pub fn paste(&mut self, text: &str) -> Result<(), EditorValidationError> {
        if text.len() > MAX_PASTE_BYTES {
            return Err(EditorValidationError::SizeLimit);
        }
        let available = MAX_DOCUMENT_BITS
            .saturating_sub(self.lines.iter().map(|line| line.bits.len()).sum::<usize>());
        let mut cleaned = String::with_capacity(text.len().min(available));
        for c in text.chars() {
            if matches!(c, ' ' | '\t' | '\r' | '\n' | '_') {
                continue;
            }
            if !matches!(c, '0' | '1') {
                return Err(EditorValidationError::InvalidCharacter(c));
            }
            if cleaned.len() >= available {
                return Err(EditorValidationError::SizeLimit);
            }
            cleaned.push(c);
        }
        self.lines[self.cursor_line]
            .bits
            .insert_str(self.cursor_bit_col, &cleaned);
        self.cursor_bit_col += cleaned.len();
        Ok(())
    }

    pub fn backspace(&mut self) {
        if self.cursor_bit_col > 0 {
            self.cursor_bit_col -= 1;
            self.lines[self.cursor_line]
                .bits
                .remove(self.cursor_bit_col);
        } else if self.cursor_line > 0 {
            let previous = self.cursor_line - 1;
            self.cursor_bit_col = self.line_len(previous);
            self.cursor_line = previous;
            self.merge_with_next(previous);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor_bit_col < self.line_len(self.cursor_line) {
            self.lines[self.cursor_line]
                .bits
                .remove(self.cursor_bit_col);
        } else if self.cursor_line + 1 < self.lines.len() {
            self.merge_with_next(self.cursor_line);
        }
    }

    /// Splits the current line at the cursor.
    pub fn enter(&mut self) {
        if self.lines.len() >= MAX_DOCUMENT_LINES {
            return;
        }
        let line = self.cursor_line;
        let column = self.cursor_bit_col;
        let tail = self.lines[line].bits.split_off(column);
        // At column 0 the content moves down, so its annotation, breakpoint
        // and execution marker move with it.
        let moves_down = column == 0 && !tail.is_empty();
        let annotation = if moves_down {
            std::mem::take(&mut self.lines[line].annotation)
        } else {
            String::new()
        };
        self.lines.insert(
            line + 1,
            BinaryLine {
                bits: tail,
                annotation,
            },
        );

        let shift = |index: usize| {
            if index > line || (index == line && moves_down) {
                index + 1
            } else {
                index
            }
        };
        self.breakpoints = self.breakpoints.iter().map(|&i| shift(i)).collect();
        self.active_exec_line = self.active_exec_line.map(shift);

        self.cursor_line += 1;
        self.cursor_bit_col = 0;
    }

    /// Inserts whole lines after the cursor line, or in its place if it is
    /// empty. The cursor ends after the last of them, so repeated calls append
    /// in order. Breakpoints and the execution marker stay with their lines.
    pub fn insert_lines(
        &mut self,
        new_lines: Vec<BinaryLine>,
    ) -> Result<(), EditorValidationError> {
        let count = new_lines.len();
        if count == 0 {
            return Ok(());
        }
        let replace = self.lines[self.cursor_line].bits.is_empty();
        if self
            .lines
            .len()
            .saturating_add(count)
            .saturating_sub(usize::from(replace))
            > MAX_DOCUMENT_LINES
            || self
                .lines
                .iter()
                .chain(&new_lines)
                .map(|line| line.bits.len())
                .sum::<usize>()
                > MAX_DOCUMENT_BITS
        {
            return Err(EditorValidationError::SizeLimit);
        }
        let at = self.cursor_line + usize::from(!replace);
        let removed = usize::from(replace);
        if replace {
            self.breakpoints.remove(&at);
            if self.active_exec_line == Some(at) {
                self.active_exec_line = None;
            }
        }
        self.lines.splice(at..at + removed, new_lines);

        let shift = |index: usize| {
            if index >= at {
                index + count - removed
            } else {
                index
            }
        };
        self.breakpoints = self.breakpoints.iter().map(|&i| shift(i)).collect();
        self.active_exec_line = self.active_exec_line.map(shift);

        self.cursor_line = at + count - 1;
        self.cursor_bit_col = self.line_len(self.cursor_line);
        Ok(())
    }

    /// Appends line `line + 1` to `line`.
    fn merge_with_next(&mut self, line: usize) {
        let next = self.lines.remove(line + 1);
        let target = &mut self.lines[line];
        if target.bits.is_empty() && !next.bits.is_empty() {
            target.annotation = next.annotation;
        } else if target.annotation.is_empty() {
            target.annotation = next.annotation;
        } else if !next.annotation.is_empty() {
            target.annotation = format!("{}; {}", target.annotation, next.annotation);
        }
        target.bits.push_str(&next.bits);

        let shift = |index: usize| if index > line { index - 1 } else { index };
        self.breakpoints = self.breakpoints.iter().map(|&i| shift(i)).collect();
        self.active_exec_line = self.active_exec_line.map(shift);
    }

    // ----- cursor -----

    /// Places the cursor, clamping both coordinates to the document.
    pub fn set_cursor(&mut self, line: usize, column: usize) {
        self.cursor_line = line.min(self.lines.len() - 1);
        self.cursor_bit_col = column.min(self.line_len(self.cursor_line));
    }

    pub fn move_up(&mut self) {
        self.set_cursor(self.cursor_line.saturating_sub(1), self.cursor_bit_col);
    }

    pub fn move_down(&mut self) {
        self.set_cursor(self.cursor_line + 1, self.cursor_bit_col);
    }

    pub fn move_left(&mut self) {
        self.set_cursor(self.cursor_line, self.cursor_bit_col.saturating_sub(1));
    }

    pub fn move_right(&mut self) {
        self.set_cursor(self.cursor_line, self.cursor_bit_col + 1);
    }

    pub fn move_home(&mut self) {
        self.cursor_bit_col = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor_bit_col = self.line_len(self.cursor_line);
    }

    // ----- breakpoints -----

    pub fn toggle_breakpoint(&mut self, line_idx: usize) {
        if line_idx < self.lines.len() && !self.breakpoints.remove(&line_idx) {
            self.breakpoints.insert(line_idx);
        }
    }

    pub fn has_breakpoint(&self, line_idx: usize) -> bool {
        self.breakpoints.contains(&line_idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> BinaryDocument {
        let mut doc = BinaryDocument::default();
        for c in text.chars() {
            match c {
                '\n' => doc.enter(),
                _ => doc.insert_char(c).unwrap(),
            }
        }
        doc
    }

    fn bits(doc: &BinaryDocument) -> Vec<&str> {
        doc.lines().iter().map(BinaryLine::bits).collect()
    }

    #[test]
    fn inserting_bits_groups_them_into_bytes() {
        let doc = typed("0100100010001001");
        assert_eq!(doc.lines()[0].bits(), "0100100010001001");
        assert_eq!(doc.lines()[0].grouped_bits(), "01001000 10001001");
        assert_eq!(doc.cursor_bit_col(), 16);
        assert_eq!(doc.parsed_lines()[0].hex(), "48 89");
    }

    #[test]
    fn inserting_in_the_middle_advances_the_cursor() {
        let mut doc = typed("00");
        doc.move_left();
        doc.insert_char('1').unwrap();
        assert_eq!(bits(&doc), ["010"]);
        assert_eq!(doc.cursor_bit_col(), 2);
    }

    #[test]
    fn non_binary_characters_are_rejected_without_mutation() {
        let mut doc = typed("101");
        for c in ['2', 'x', '@', ' '] {
            assert_eq!(
                doc.insert_char(c),
                Err(EditorValidationError::InvalidCharacter(c))
            );
        }
        assert_eq!(bits(&doc), ["101"]);
        assert_eq!(doc.cursor_bit_col(), 3);
    }

    #[test]
    fn paste_strips_separators_and_is_all_or_nothing() {
        let mut doc = BinaryDocument::default();
        doc.paste(" 0100_1000\r\n\t10001001 ").unwrap();
        assert_eq!(bits(&doc), ["0100100010001001"]);
        assert!(doc.paste("1111 0x").is_err());
        assert_eq!(bits(&doc), ["0100100010001001"]);
        assert_eq!(doc.cursor_bit_col(), 16);
    }

    #[test]
    fn backspace_removes_bits_and_merges_lines() {
        let mut doc = typed("11\n00");
        doc.backspace();
        assert_eq!(bits(&doc), ["11", "0"]);
        doc.move_home();
        doc.backspace();
        assert_eq!(bits(&doc), ["110"]);
        assert_eq!((doc.cursor_line(), doc.cursor_bit_col()), (0, 2));
        doc.move_home();
        doc.backspace();
        assert_eq!(bits(&doc), ["110"]);
    }

    #[test]
    fn delete_removes_bits_and_merges_the_next_line() {
        let mut doc = typed("10\n01");
        doc.set_cursor(0, 0);
        doc.delete();
        assert_eq!(bits(&doc), ["0", "01"]);
        doc.move_end();
        doc.delete();
        assert_eq!(bits(&doc), ["001"]);
        doc.move_end();
        doc.delete();
        assert_eq!(bits(&doc), ["001"]);
    }

    #[test]
    fn enter_splits_at_the_cursor() {
        let mut doc = typed("1111");
        doc.set_cursor(0, 1);
        doc.enter();
        assert_eq!(bits(&doc), ["1", "111"]);
        assert_eq!((doc.cursor_line(), doc.cursor_bit_col()), (1, 0));
    }

    #[test]
    fn breakpoints_and_markers_follow_their_line() {
        let mut doc = typed("1\n0");
        doc.toggle_breakpoint(1);
        doc.active_exec_line = Some(1);
        doc.set_cursor(1, 0);
        doc.enter();
        assert!(doc.has_breakpoint(2) && !doc.has_breakpoint(1));
        assert_eq!(doc.active_exec_line, Some(2));
        doc.backspace();
        assert!(doc.has_breakpoint(1) && !doc.has_breakpoint(2));
        assert_eq!(doc.active_exec_line, Some(1));
        doc.toggle_breakpoint(1);
        doc.toggle_breakpoint(99);
        assert!(!doc.has_breakpoint(1) && !doc.has_breakpoint(99));
    }

    #[test]
    fn merging_keeps_annotations() {
        let mut doc = BinaryDocument::from_lines(vec![
            BinaryLine::from_bytes(&[0x90], "nop"),
            BinaryLine::from_bytes(&[0xF4], "hlt"),
        ]);
        doc.move_end();
        doc.delete();
        assert_eq!(doc.lines()[0].annotation, "nop; hlt");
    }

    #[test]
    fn cursor_is_clamped() {
        let mut doc = typed("1111\n1");
        doc.set_cursor(0, 4);
        doc.move_right();
        assert_eq!(doc.cursor_bit_col(), 4);
        doc.move_down();
        assert_eq!((doc.cursor_line(), doc.cursor_bit_col()), (1, 1));
        doc.move_down();
        assert_eq!(doc.cursor_line(), 1);
        doc.move_up();
        doc.move_up();
        doc.move_home();
        doc.move_left();
        assert_eq!((doc.cursor_line(), doc.cursor_bit_col()), (0, 0));
        doc.set_cursor(99, 99);
        assert_eq!((doc.cursor_line(), doc.cursor_bit_col()), (1, 1));
    }

    #[test]
    fn offsets_accumulate_across_multi_byte_lines() {
        let doc = BinaryDocument::from_lines(vec![
            BinaryLine::from_bytes(&[0x31, 0xC0], ""),
            BinaryLine::from_bytes(&[0x48, 0x89, 0xE5], ""),
            BinaryLine::from_bytes(&[0x90], ""),
        ]);
        let offsets: Vec<usize> = doc.parsed_lines().iter().map(|l| l.offset_bytes).collect();
        assert_eq!(offsets, [0x0000, 0x0002, 0x0005]);
    }

    #[test]
    fn incomplete_lines_are_flagged_and_take_no_space() {
        let doc = typed("10010000\n10110\n\n11110100");
        let parsed = doc.parsed_lines();
        assert_eq!(
            parsed[1].status,
            LineStatus::IncompleteByte { missing_bits: 3 }
        );
        assert_eq!(parsed[2].status, LineStatus::Empty);
        assert_eq!(parsed[3].offset_bytes, 1);
        assert_eq!(
            doc.to_machine_bytes(),
            Err(EditorValidationError::IncompleteByte {
                line: 1,
                missing_bits: 3
            })
        );
    }

    #[test]
    fn a_valid_document_compiles_to_bytes() {
        let doc = typed("010010001000100111100101\n\n11000011");
        assert_eq!(doc.to_machine_bytes(), Ok(vec![0x48, 0x89, 0xE5, 0xC3]));
        assert_eq!(doc.parsed_lines()[0].hex(), "48 89 E5");
        assert_eq!(BinaryDocument::default().to_machine_bytes(), Ok(vec![]));
    }
}
