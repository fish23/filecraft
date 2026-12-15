//! The internal viewer (FC-VWR-01, D-34 b): F3, the same in every frontend.
//!
//! Only a window of the file is in memory ([`WINDOW`] bytes around what is shown), read off the
//! UI thread, so a file larger than the RAM opens and End reaches its last line by seeking.
//! Text rows end at a newline or after [`MAX_LINE`] bytes; invalid UTF-8 shows as U+FFFD.
//! Binary files (a NUL, or mostly invalid UTF-8 or control bytes at the start) open as hex:
//! offset, 16 bytes, ASCII. F4 switches. The viewer fills the window; text rows are cut to its
//! width and scroll sideways (Left/Right), or F2 wraps them at the width (D-42 a).

use std::sync::mpsc;

/// Bytes held in memory at most.
pub const WINDOW: u64 = 256 << 10;
/// Longest text row; a longer line continues on the next row.
pub const MAX_LINE: u64 = 2048;
/// The window must reach this far behind and ahead of the top row.
const BEHIND: u64 = 16 << 10;
const AHEAD: u64 = 64 << 10;
/// What decides text or hex.
const SAMPLE: usize = 8 << 10;

pub use filecraft_engine::WindowReader;

type Loaded = Result<(Vec<u8>, bool), String>;

struct Window {
    start: u64,
    bytes: Vec<u8>,
    eof: bool,
}

impl Window {
    fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    fn slice(&self, from: u64, to: u64) -> &[u8] {
        let a = usize::try_from(from.saturating_sub(self.start)).unwrap_or(usize::MAX).min(self.bytes.len());
        let b = usize::try_from(to.saturating_sub(self.start)).unwrap_or(usize::MAX).min(self.bytes.len());
        self.bytes.get(a..b.max(a)).unwrap_or_default()
    }
}

pub struct Viewer {
    pub title: String,
    pub error: Option<String>,
    /// File size, when the file system knows it.
    pub size: Option<u64>,
    hex: bool,
    decided: bool,
    top: u64,
    page: usize,
    window: Option<Window>,
    pending: Option<(u64, mpsc::Receiver<Loaded>)>,
    reader: WindowReader,
    /// End was asked for before the last window arrived.
    to_end: bool,
    /// Columns of a row, the first column shown, wrap (D-42 a) and the screen row of the top
    /// text row when wrapped.
    width: usize,
    left: usize,
    wrap: bool,
    sub: usize,
}

/// Whether the start of a file looks binary.
fn binary(sample: &[u8]) -> bool {
    if sample.contains(&0) {
        return true;
    }
    let text = String::from_utf8_lossy(sample);
    let bad = text.chars().filter(|&c| c == '\u{fffd}' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\x0c' | '\x1b'))).count();
    bad * 10 > text.chars().count().max(1)
}

fn text_row(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes)
        .chars()
        .flat_map(|c| match c {
            '\t' => vec![' '; 4],
            c if c.is_control() => vec!['.'],
            c => vec![c],
        })
        .collect()
}

fn hex_row(offset: u64, bytes: &[u8]) -> String {
    let mut s = format!("{offset:08x} ");
    for i in 0..16 {
        if i == 8 {
            s.push(' ');
        }
        match bytes.get(i) {
            Some(b) => s.push_str(&format!(" {b:02x}")),
            None => s.push_str("   "),
        }
    }
    s.push_str("  |");
    s.extend(bytes.iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { char::from(b) } else { '.' }));
    s.push('|');
    s
}

impl Viewer {
    pub fn new(title: String, size: Option<u64>, reader: WindowReader) -> Viewer {
        let mut v = Viewer {
            title,
            error: None,
            size,
            hex: false,
            decided: false,
            top: 0,
            page: 20,
            window: None,
            pending: None,
            reader,
            to_end: false,
            // Quick View does not set a width: its rows are whole (the frontend cuts them).
            width: MAX_LINE as usize,
            left: 0,
            wrap: false,
            sub: 0,
        };
        v.request(0);
        v
    }

    /// Whether a window is still being read.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Hex view (binary files open in it, F4 switches).
    pub fn hex(&self) -> bool {
        self.hex
    }

    /// Byte offset of the first visible row.
    pub fn top(&self) -> u64 {
        self.top
    }

    /// Bytes of the file held in memory.
    pub fn window_len(&self) -> usize {
        self.window.as_ref().map_or(0, |w| w.bytes.len())
    }

    /// Rows a page has (the frontend sets it from its height).
    pub fn set_page(&mut self, rows: usize) {
        self.page = rows.max(1);
    }

    pub fn page(&self) -> usize {
        self.page
    }

    /// Columns a row has (the frontend sets it from its width).
    pub fn set_width(&mut self, cols: usize) {
        self.width = cols.max(1);
        self.clamp_left();
    }

    pub fn width(&self) -> usize {
        self.width
    }

    /// F2: long lines wrap at the width (D-42 a).
    pub fn wrap(&self) -> bool {
        self.wrap
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.left = 0;
        self.sub = 0;
    }

    /// The first column shown (sideways scroll without wrap).
    pub fn left(&self) -> usize {
        self.left
    }

    /// Left/Right: scroll sideways by `cols` (negative: left), no further than the longest row
    /// on the page needs. Wrapped text and hex do not scroll sideways.
    pub fn scroll_x(&mut self, cols: i64) {
        if self.hex || self.wrap {
            self.left = 0;
            return;
        }
        self.left = usize::try_from(i64::try_from(self.left).unwrap_or(i64::MAX).saturating_add(cols).max(0)).unwrap_or(0);
        self.clamp_left();
    }

    fn clamp_left(&mut self) {
        let longest = self.lines(self.page).iter().map(|l| l.chars().count()).max().unwrap_or(0);
        self.left = self.left.min(longest.saturating_sub(self.width));
    }

    /// Screen rows of the text row starting at `p` when wrapped (at least one).
    fn pieces(&self, p: u64) -> usize {
        let Some(w) = &self.window else { return 1 };
        let Some(next) = self.next_row(p) else { return 1 };
        text_row(w.slice(p, next)).chars().count().div_ceil(self.width).max(1)
    }

    /// The first `n` whole text rows from the top (no cut, no wrap).
    fn lines(&self, n: usize) -> Vec<String> {
        let Some(w) = &self.window else { return Vec::new() };
        let mut out = Vec::new();
        let mut p = self.top;
        while out.len() < n {
            let Some(next) = self.next_row(p) else { break };
            if next <= p {
                break;
            }
            out.push(text_row(w.slice(p, next)));
            p = next;
        }
        out
    }

    fn request(&mut self, start: u64) {
        if self.pending.as_ref().is_some_and(|(s, _)| *s == start) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let reader = self.reader.clone();
        std::thread::spawn(move || {
            let _ = tx.send(reader(start, WINDOW).map_err(|e| e.message));
        });
        self.pending = Some((start, rx));
    }

    /// Takes a window that arrived and asks for the next one if the top moved away. Returns
    /// whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some((start, rx)) = &self.pending {
            match rx.try_recv() {
                Ok(Ok((bytes, eof))) => {
                    let start = *start;
                    self.pending = None;
                    if !self.decided && start == 0 {
                        self.hex = binary(bytes.get(..SAMPLE.min(bytes.len())).unwrap_or_default());
                        self.decided = true;
                    }
                    if eof {
                        self.size = Some(start + bytes.len() as u64);
                    }
                    self.window = Some(Window { start, bytes, eof });
                    changed = true;
                    if self.to_end && self.window.as_ref().is_some_and(|w| w.eof) {
                        self.to_end = false;
                        self.end_now();
                    }
                }
                Ok(Err(e)) => {
                    self.pending = None;
                    self.error = Some(e);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    changed = true;
                }
            }
        }
        self.ensure();
        changed
    }

    /// Asks for a window around the top row when the one in memory does not cover it.
    fn ensure(&mut self) {
        if self.error.is_some() || self.pending.is_some() || self.to_end {
            return;
        }
        let from = self.top.saturating_sub(BEHIND);
        let to = self.size.map_or(self.top + AHEAD, |s| (self.top + AHEAD).min(s));
        let covered = self.window.as_ref().is_some_and(|w| w.start <= from && (w.end() >= to || w.eof));
        if !covered {
            self.request(self.top.saturating_sub(WINDOW / 4));
        }
    }

    /// Where the text row after the one starting at `p` starts; `None` past the end or when the
    /// window does not reach it yet.
    fn next_row(&self, p: u64) -> Option<u64> {
        let w = self.window.as_ref()?;
        if p < w.start || p >= w.end() {
            return None;
        }
        let limit = (p + MAX_LINE).min(w.end());
        if let Some(i) = w.slice(p, limit).iter().position(|&b| b == b'\n') {
            return Some(p + i as u64 + 1);
        }
        if limit == p + MAX_LINE {
            Some(limit)
        } else if w.eof {
            Some(w.end())
        } else {
            None
        }
    }

    /// Where the text row holding byte `p - 1` starts.
    fn prev_row(&self, p: u64) -> Option<u64> {
        let w = self.window.as_ref()?;
        if p == 0 || p <= w.start || p > w.end() {
            return None;
        }
        let last = p - 1;
        let hard = w.slice(w.start, last).iter().rposition(|&b| b == b'\n').map_or(w.start, |i| w.start + i as u64 + 1);
        Some(hard + (last - hard) / MAX_LINE * MAX_LINE)
    }

    fn last_hex_row(&self) -> u64 {
        self.size.unwrap_or(0).saturating_sub(1) / 16 * 16
    }

    /// The first `n` visible rows (as far as the window in memory reaches): hex rows, text rows
    /// cut to the width from the first column shown, or wrapped pieces of the width.
    pub fn rows(&self, n: usize) -> Vec<String> {
        let Some(w) = &self.window else { return Vec::new() };
        if self.hex {
            let mut out = Vec::new();
            let mut p = self.top;
            while out.len() < n {
                if p >= w.end() || self.size.is_some_and(|s| p >= s) {
                    break;
                }
                out.push(hex_row(p, w.slice(p, p + 16)));
                p += 16;
            }
            return out;
        }
        if !self.wrap {
            return self.lines(n).into_iter().map(|l| l.chars().skip(self.left).take(self.width).collect()).collect();
        }
        let mut out = Vec::new();
        let mut skip = self.sub;
        // Each text row gives at least one piece, so `n` rows are enough.
        for line in self.lines(n + 1) {
            let chars: Vec<char> = line.chars().collect();
            let pieces: Vec<String> =
                if chars.is_empty() { vec![String::new()] } else { chars.chunks(self.width).map(|c| c.iter().collect()).collect() };
            for piece in pieces.into_iter().skip(skip) {
                if out.len() == n {
                    return out;
                }
                out.push(piece);
            }
            skip = 0;
        }
        out
    }

    pub fn down(&mut self, rows: usize) {
        for _ in 0..rows {
            if self.hex {
                self.top = (self.top + 16).min(self.last_hex_row());
            } else if self.wrap && self.sub + 1 < self.pieces(self.top) {
                self.sub += 1;
            } else {
                match self.next_row(self.top) {
                    Some(n) if self.size.is_none_or(|s| n < s) && self.window.as_ref().is_some_and(|w| n < w.end() || !w.eof) => {
                        self.top = n;
                        self.sub = 0;
                    }
                    _ => break,
                }
            }
        }
        self.ensure();
    }

    pub fn up(&mut self, rows: usize) {
        for _ in 0..rows {
            if self.hex {
                self.top = self.top.saturating_sub(16);
            } else if self.wrap && self.sub > 0 {
                self.sub -= 1;
            } else {
                match self.prev_row(self.top) {
                    Some(p) => {
                        self.top = p;
                        self.sub = if self.wrap { self.pieces(p) - 1 } else { 0 };
                    }
                    None => break,
                }
            }
        }
        self.ensure();
    }

    pub fn home(&mut self) {
        self.top = 0;
        self.sub = 0;
        self.to_end = false;
        self.ensure();
    }

    /// The last page: hex by arithmetic; text from a window at the end of the file.
    pub fn end(&mut self) {
        if self.hex {
            self.top = self.last_hex_row().saturating_sub(16 * (self.page as u64 - 1));
            self.ensure();
            return;
        }
        let Some(size) = self.size else { return };
        if self.window.as_ref().is_some_and(|w| w.eof && w.start <= size.saturating_sub(AHEAD)) {
            self.end_now();
        } else {
            self.to_end = true;
            self.pending = None;
            self.request(size.saturating_sub(WINDOW));
        }
    }

    fn end_now(&mut self) {
        self.sub = 0;
        let Some(end) = self.window.as_ref().map(Window::end) else { return };
        let mut p = end;
        for _ in 0..self.page {
            match self.prev_row(p) {
                Some(q) => p = q,
                None => break,
            }
        }
        self.top = p;
        self.ensure();
    }

    /// F4: hex ↔ text, keeping the place.
    pub fn toggle_hex(&mut self) {
        self.hex = !self.hex;
        self.left = 0;
        self.sub = 0;
        self.top = if self.hex { self.top / 16 * 16 } else { self.prev_row(self.top + 1).unwrap_or(self.top) };
        self.ensure();
    }
}
