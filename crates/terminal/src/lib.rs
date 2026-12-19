//! The built-in terminal's core (D-48, docs/PLAN-terminal.md): a program on a pseudoterminal
//! ([`pty`]) and the screen it draws (the `vt100` emulator, only used through [`Terminal`]).
//! The frontends draw [`Terminal::screen`] and send bytes; nothing here knows a GUI or a TUI.

pub mod mouse;
pub mod palette;
pub mod pty;

use std::ffi::OsString;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use pty::{CHILD_FLAG, Wake, child_main};
pub use vt100::{Cell, Color, CursorStyle, MouseProtocolEncoding, MouseProtocolMode, Screen};

/// One [`Terminal::pump`] works at most about this long, then says there is more.
const SLICE: Duration = Duration::from_millis(8);
/// After the end of the program its last output is awaited this long (a job left in the
/// background can keep the terminal open).
const LAST_WORDS: Duration = Duration::from_millis(200);

pub struct Options {
    pub argv: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the inherited ones.
    pub env: Vec<(String, String)>,
    /// The program that understands [`CHILD_FLAG`]: the launcher itself.
    pub helper: PathBuf,
    pub rows: u16,
    pub cols: u16,
    /// Lines of history kept.
    pub scrollback: usize,
}

/// What one [`Terminal::pump`] brought.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Pumped {
    pub output: bool,
    pub bell: bool,
    /// Call again soon: output waits, or the end is being awaited.
    pub more: bool,
    /// The program ended and all it wrote is on the screen.
    pub exited: bool,
}

/// What the emulator itself does not do: the bell, the title, answers to questions. The
/// clipboard (OSC 52) is left out on purpose: output must not read or write it.
#[derive(Default)]
struct Extras {
    bell: bool,
    title: String,
    answers: Vec<u8>,
}

impl vt100::Callbacks for Extras {
    fn audible_bell(&mut self, _: &mut Screen) {
        self.bell = true;
    }

    fn visual_bell(&mut self, _: &mut Screen) {
        self.bell = true;
    }

    fn set_window_title(&mut self, _: &mut Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title).chars().filter(|c| !c.is_control()).take(200).collect();
    }

    fn unhandled_csi(&mut self, screen: &mut Screen, i1: Option<u8>, i2: Option<u8>, params: &[&[u16]], c: char) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, i2, c, first) {
            (None, None, 'n', 5) => self.answers.extend(b"\x1b[0n"),
            (None, None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.answers.extend(format!("\x1b[{};{}R", row + 1, col + 1).bytes());
            }
            // A VT220 with ANSI colours.
            (None, None, 'c', 0) => self.answers.extend(b"\x1b[?62;22c"),
            (Some(b'>'), None, 'c', 0) => self.answers.extend(b"\x1b[>0;0;0c"),
            _ => {}
        }
    }
}

pub struct Terminal {
    pty: pty::Pty,
    parser: vt100::Parser<Extras>,
    ended_at: Option<Instant>,
}

fn at_least_one(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

impl Terminal {
    /// Starts the program. `wake` is called (from other threads) whenever [`Terminal::pump`]
    /// has something to do.
    pub fn spawn(o: Options, wake: Wake) -> std::io::Result<Terminal> {
        let (rows, cols) = (at_least_one(o.rows), at_least_one(o.cols));
        let parser = vt100::Parser::new_with_callbacks(rows, cols, o.scrollback, Extras::default());
        let o = Options { rows: rows.get(), cols: cols.get(), ..o };
        Ok(Terminal { pty: pty::Pty::spawn(&o, wake)?, parser, ended_at: None })
    }

    /// Puts what the program wrote on the screen, for a few milliseconds at most.
    pub fn pump(&mut self) -> Pumped {
        let start = Instant::now();
        let mut p = Pumped::default();
        let ended = self.pty.ended();
        let drained = self.pty.drained();
        while let Ok(bytes) = self.pty.output.try_recv() {
            // Small pieces: the emulator needs longer for some output than for other.
            for piece in bytes.chunks(4096) {
                self.parser.process(piece);
            }
            p.output = true;
            if start.elapsed() >= SLICE {
                p.more = true;
                break;
            }
        }
        let extras = self.parser.callbacks_mut();
        p.bell = std::mem::take(&mut extras.bell);
        if !extras.answers.is_empty() {
            self.pty.write(std::mem::take(&mut extras.answers));
        }
        if ended {
            let at = *self.ended_at.get_or_insert_with(Instant::now);
            p.exited = !p.more && (drained || at.elapsed() >= LAST_WORDS);
            p.more |= !p.exited;
        }
        p
    }

    /// Sends input to the program; never waits for it.
    pub fn write(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.pty.write(bytes.to_vec());
        }
    }

    /// Pasted text: marked as such when the program asked for it, so that a shell does not run
    /// its lines. Escape characters are dropped, the text cannot end the mark itself.
    pub fn paste(&self, text: &str) {
        let clean: String = text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
        if clean.is_empty() {
            return;
        }
        if self.screen().bracketed_paste() {
            self.write(format!("\x1b[200~{clean}\x1b[201~").as_bytes());
        } else {
            self.write(clean.as_bytes());
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (at_least_one(rows), at_least_one(cols));
        if self.screen().size() != (rows, cols) {
            self.parser.set_size(rows, cols);
            self.pty.resize(rows.get(), cols.get());
        }
    }

    /// Ends the shell and what runs in it, waiting up to `limit` for it.
    pub fn close(self, limit: Duration) {
        self.pty.close(limit);
    }

    /// The shell runs a program (it does not wait at its prompt).
    pub fn busy(&self) -> bool {
        self.pty.busy()
    }

    /// Process ID of the shell.
    pub fn pid(&self) -> u32 {
        self.pty.pid()
    }

    /// Where the shell is now.
    pub fn shell_cwd(&self) -> Option<PathBuf> {
        if self.pty.ended() {
            return None;
        }
        // fs-audit: allow (the process's own entry in /proc, not a user path)
        std::fs::read_link(format!("/proc/{}/cwd", self.pid())).ok()
    }

    pub fn screen(&self) -> &Screen {
        self.parser.screen()
    }

    /// Shows the history `lines` above the end (0: the live screen).
    pub fn scroll_to(&mut self, lines: usize) {
        self.parser.screen_mut().set_scrollback(lines);
    }

    /// The line at the top of the view, counted from the oldest line kept.
    pub fn top_line(&self) -> usize {
        self.screen().scrollback_len().saturating_sub(self.screen().scrollback())
    }

    /// The text from one cell to another (both included), lines counted as [`Terminal::top_line`]
    /// does; lines the terminal wrapped are joined, spaces at their ends dropped.
    pub fn text(&mut self, from: (usize, u16), to: (usize, u16)) -> String {
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        let view = self.screen().scrollback();
        let (rows, cols) = (usize::from(self.screen().size().0.get()), self.screen().size().1.get());
        let kept = self.screen().scrollback_len();
        let mut out = String::new();
        for line in from.0..=to.0.min(kept + rows - 1) {
            self.scroll_to(kept.saturating_sub(line));
            let row = u16::try_from(line.saturating_sub(kept)).unwrap_or(u16::MAX);
            let screen = self.parser.screen();
            let start = if line == from.0 { from.1 } else { 0 };
            let end = if line == to.0 { to.1.min(cols - 1) } else { cols - 1 };
            let mut text = String::new();
            for col in start..=end {
                match screen.cell(row, col) {
                    Some(c) if c.is_wide_continuation() => {}
                    Some(c) if c.has_contents() => text.push_str(c.contents()),
                    _ => text.push(' '),
                }
            }
            if line < to.0 && screen.row_wrapped(row) {
                out.push_str(&text);
            } else {
                out.push_str(text.trim_end());
                if line < to.0 {
                    out.push('\n');
                }
            }
        }
        self.scroll_to(view);
        out
    }

    /// The word (or run of other characters that belong together) at a cell of the view, as its
    /// first and last column.
    pub fn word_at(&self, row: u16, col: u16) -> (u16, u16) {
        let screen = self.screen();
        // Paths, options and addresses stay whole.
        let part = |c: u16| {
            screen.cell(row, c).is_some_and(|c| {
                c.is_wide_continuation() || c.contents().chars().next().is_some_and(|x| x.is_alphanumeric() || "_-./~:@%+=?&#".contains(x))
            })
        };
        if !part(col) {
            return (col, col);
        }
        let last = screen.size().1.get() - 1;
        let first = (0..col).rev().take_while(|c| part(*c)).last().unwrap_or(col);
        (first, (col + 1..=last).take_while(|c| part(*c)).last().unwrap_or(col))
    }

    /// The title the program set, without control characters.
    pub fn title(&self) -> &str {
        &self.parser.callbacks().title
    }
}
