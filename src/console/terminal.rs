//! ANSI SGR parser and the scrollback behind the console pane.
//!
//! Each line of program output keeps its raw bytes and the parser state it
//! started in. That handles escape sequences split across writes, and lets
//! Step Back remove output byte by byte.

/// Lines kept in the scrollback.
pub const MAX_SCROLLBACK: usize = 500;
/// Program output is wrapped onto a new line after this many bytes.
pub const MAX_LINE_BYTES: usize = 512;
/// Longest CSI parameter string; longer sequences are abandoned.
const MAX_CSI_PARAMS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
}

const COLORS: [AnsiColor; 8] = [
    AnsiColor::Black,
    AnsiColor::Red,
    AnsiColor::Green,
    AnsiColor::Yellow,
    AnsiColor::Blue,
    AnsiColor::Magenta,
    AnsiColor::Cyan,
    AnsiColor::White,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnsiStyle {
    /// `None` is the terminal's default foreground.
    pub color: Option<AnsiColor>,
    pub bright: bool,
    pub bold: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSegment {
    pub text: String,
    pub style: AnsiStyle,
}

#[derive(Clone, Debug, Default)]
enum Escape {
    #[default]
    Ground,
    /// After ESC.
    Start,
    /// After ESC `[`, holding the parameter bytes so far.
    Csi(Vec<u8>),
}

/// Parser state that survives between chunks of output.
#[derive(Clone, Debug, Default)]
pub struct AnsiParser {
    style: AnsiStyle,
    escape: Escape,
}

impl AnsiParser {
    fn is_ground(&self) -> bool {
        matches!(self.escape, Escape::Ground)
    }

    /// Abandons an unfinished sequence. The style carries over.
    fn end_line(&mut self) {
        self.escape = Escape::Ground;
    }

    /// Parses `bytes`, appending the visible text to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<StyledSegment>) {
        let mut run = Vec::new();
        for &byte in bytes {
            match std::mem::take(&mut self.escape) {
                Escape::Ground => match byte {
                    0x1B => self.escape = Escape::Start,
                    b'\r' => {}
                    _ => run.push(byte),
                },
                Escape::Start => match byte {
                    b'[' => self.escape = Escape::Csi(Vec::new()),
                    0x1B => self.escape = Escape::Start,
                    // Other escape sequences are dropped.
                    _ => {}
                },
                Escape::Csi(mut params) => match byte {
                    // A final byte. Only SGR (`m`) has a visible effect.
                    0x40..=0x7E => {
                        if byte == b'm' {
                            flush(&mut run, self.style, out);
                            self.apply_sgr(&params);
                        }
                    }
                    0x20..=0x3F if params.len() < MAX_CSI_PARAMS => {
                        params.push(byte);
                        self.escape = Escape::Csi(params);
                    }
                    _ => {}
                },
            }
        }
        flush(&mut run, self.style, out);
    }

    fn apply_sgr(&mut self, params: &[u8]) {
        let text = String::from_utf8_lossy(params);
        let mut codes = text.split(';').map(|code| {
            if code.is_empty() {
                0
            } else {
                code.parse::<u16>().unwrap_or(u16::MAX)
            }
        });
        while let Some(code) = codes.next() {
            match code {
                0 => self.style = AnsiStyle::default(),
                1 => self.style.bold = true,
                22 => self.style.bold = false,
                30..=37 => {
                    self.style.color = Some(COLORS[usize::from(code - 30)]);
                    self.style.bright = false;
                }
                90..=97 => {
                    self.style.color = Some(COLORS[usize::from(code - 90)]);
                    self.style.bright = true;
                }
                39 => {
                    self.style.color = None;
                    self.style.bright = false;
                }
                // 256-color and RGB are not rendered; skip their arguments.
                38 | 48 => match codes.next() {
                    Some(5) => {
                        codes.next();
                    }
                    Some(2) => {
                        codes.nth(2);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

/// Moves `run` into `out`, merging it with a segment of the same style.
fn flush(run: &mut Vec<u8>, style: AnsiStyle, out: &mut Vec<StyledSegment>) {
    if run.is_empty() {
        return;
    }
    let text: String = String::from_utf8_lossy(run)
        .chars()
        .map(|c| {
            if c.is_control() && c != '\t' && c != '\n' {
                '·'
            } else {
                c
            }
        })
        .collect();
    run.clear();
    match out.last_mut() {
        Some(last) if last.style == style => last.text.push_str(&text),
        _ => out.push(StyledSegment { text, style }),
    }
}

/// Where a line of program output came from.
struct Origin {
    /// Position of its first byte in the program's terminal transcript.
    start: u64,
    bytes: Vec<u8>,
    /// Parser state in front of the first byte.
    initial: AnsiParser,
    /// Position of the newline that ended it.
    end: Option<u64>,
}

pub struct TermLine {
    pub segments: Vec<StyledSegment>,
    /// `None` for the IDE's messages and for output of earlier sessions.
    origin: Option<Origin>,
}

#[derive(Default)]
pub struct Terminal {
    lines: Vec<TermLine>,
    /// The plain text of each line, parallel to `lines`.
    text: Vec<String>,
    parser: AnsiParser,
    /// The last line is program output without a newline yet.
    open: bool,
}

impl Terminal {
    pub fn lines(&self) -> &[TermLine] {
        &self.lines
    }

    pub fn text(&self) -> &[String] {
        &self.text
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Adds a message from the IDE itself.
    pub fn print(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.open = false;
        let segments = vec![StyledSegment {
            text: message.clone(),
            style: AnsiStyle::default(),
        }];
        self.push(
            TermLine {
                segments,
                origin: None,
            },
            message,
        );
    }

    fn push(&mut self, line: TermLine, text: String) {
        self.lines.push(line);
        self.text.push(text);
        if self.lines.len() > MAX_SCROLLBACK {
            self.lines.remove(0);
            self.text.remove(0);
        }
    }

    /// Appends program output whose first byte is at transcript position
    /// `first`.
    pub fn write(&mut self, first: u64, data: &[u8]) {
        let mut scratch = Vec::new();
        for (index, &byte) in data.iter().enumerate() {
            let position = first.saturating_add(index as u64);
            if !self.open {
                let origin = Origin {
                    start: position,
                    bytes: Vec::new(),
                    initial: self.parser.clone(),
                    end: None,
                };
                self.push(
                    TermLine {
                        segments: Vec::new(),
                        origin: Some(origin),
                    },
                    String::new(),
                );
                self.open = true;
            }
            let Some(origin) = self.lines.last_mut().and_then(|line| line.origin.as_mut()) else {
                continue;
            };
            if byte == b'\n' {
                origin.end = Some(position);
                self.parser.end_line();
                self.open = false;
            } else {
                origin.bytes.push(byte);
                self.parser.feed(&[byte], &mut scratch);
                scratch.clear();
                let length = origin.bytes.len();
                // Never wrap inside an escape sequence, within reason.
                self.open = length < MAX_LINE_BYTES
                    || (!self.parser.is_ground() && length < 2 * MAX_LINE_BYTES);
            }
            // Rendered once per line or write, not once per byte.
            if !self.open {
                self.render_line(self.lines.len() - 1);
            }
        }
        if self.open {
            self.render_line(self.lines.len() - 1);
        }
    }

    /// Re-parses a program line and returns the parser state after it.
    fn render_line(&mut self, index: usize) -> Option<AnsiParser> {
        let line = &mut self.lines[index];
        let origin = line.origin.as_ref()?;
        let mut parser = origin.initial.clone();
        line.segments.clear();
        parser.feed(&origin.bytes, &mut line.segments);
        self.text[index] = line.segments.iter().map(|s| s.text.as_str()).collect();
        Some(parser)
    }

    /// Removes program output at or after transcript position `length`.
    pub fn rewind(&mut self, length: u64) {
        for index in (0..self.lines.len()).rev() {
            let Some(origin) = self.lines[index].origin.as_mut() else {
                continue;
            };
            if origin.start >= length {
                self.parser = origin.initial.clone();
                self.lines.remove(index);
                self.text.remove(index);
                continue;
            }
            let mut changed = false;
            if origin.end.is_some_and(|end| end >= length) {
                origin.end = None;
                changed = true;
            }
            let keep = (length - origin.start) as usize;
            if origin.bytes.len() > keep {
                origin.bytes.truncate(keep);
                changed = true;
            }
            if changed {
                if let Some(parser) = self.render_line(index) {
                    self.parser = parser;
                }
            }
            // Earlier lines ended before this one started.
            break;
        }
        self.open = matches!(
            self.lines.last().and_then(|line| line.origin.as_ref()),
            Some(origin) if origin.end.is_none() && origin.bytes.len() < MAX_LINE_BYTES
        );
    }

    /// Everything the current session's program has put on screen, without
    /// escape sequences.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn program_text(&self) -> String {
        let mut out = String::new();
        for (line, text) in self.lines.iter().zip(&self.text) {
            if let Some(origin) = &line.origin {
                out.push_str(text);
                if origin.end.is_some() {
                    out.push('\n');
                }
            }
        }
        out
    }

    /// Keeps the scrollback but detaches it from the program that wrote it, so
    /// that a new session cannot rewind it or inherit its colors.
    pub fn end_session(&mut self) {
        for line in &mut self.lines {
            line.origin = None;
        }
        self.parser = AnsiParser::default();
        self.open = false;
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.text.clear();
        self.open = false;
    }
}
