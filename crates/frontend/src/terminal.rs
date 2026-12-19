//! The built-in terminal under the panels (D-48): when it shows, who has the keys, how high it
//! is, and what bytes a key sends. The frontends draw [`Frontend::terminal`]'s screen and hand
//! over keys they translated to [`TermCode`]s.

use std::sync::Arc;
use std::time::{Duration, Instant};

use filecraft_terminal::mouse::{self, Button, Mouse};
use filecraft_terminal::{CursorStyle, MouseProtocolMode, Options, Terminal};
use serde_json::json;

use crate::state::{Dialog, Frontend, target};
use crate::{Action, Key, Mods};

/// Bounds and step of `terminal.height` in per cent.
const HEIGHT: (u64, u64) = (10, 90);
const STEP: u64 = 5;
/// How long the frame lights up for a bell.
const BELL: Duration = Duration::from_millis(250);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// How long the end of the shell is awaited when FileCraft quits.
const LAST_MOMENT: Duration = Duration::from_millis(500);

/// A key for the program in the terminal: one the panels know too, or any character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TermCode {
    Key(Key),
    Char(char),
}

#[derive(Default)]
pub(crate) struct Pane {
    term: Option<Terminal>,
    visible: bool,
    focused: bool,
    /// Alt+Z: over the whole window.
    full: bool,
    height: u64,
    fullscreen_apps: bool,
    more: bool,
    running: bool,
    bell: Option<Instant>,
    /// `terminal.bell` = `alert` and the bell rang: the frontend passes it on.
    alert: bool,
    /// What the mouse marked: from a cell to a cell, lines counted as the terminal does.
    marked: Option<((usize, u16), (usize, u16))>,
    /// The button went down here; it marks once the mouse moves.
    pressed: Option<(usize, u16)>,
    /// The program has a button held: its moves and its release are the program's too.
    program_button: Option<Button>,
    last_cell: Option<(u16, u16)>,
    last_click: Option<(Instant, (usize, u16))>,
    /// The last output; none yet: the shell still starts.
    output: Option<Instant>,
}

impl Frontend {
    pub(crate) fn sync_terminal(&mut self) {
        let setting = |fe: &Frontend, key: &str| fe.engine().setting(key).unwrap_or_default();
        self.term.height = setting(self, "terminal.height").as_u64().unwrap_or(35);
        self.term.fullscreen_apps = setting(self, "terminal.fullscreen_apps").as_bool().unwrap_or(true);
    }

    fn terminal_flag(&self, key: &str) -> bool {
        self.engine().setting(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// The cursor's shape: the program's, else `terminal.cursor`.
    pub fn terminal_cursor(&self) -> CursorStyle {
        let asked = self.term.term.as_ref().map_or(CursorStyle::Default, |t| t.screen().cursor_style());
        if asked != CursorStyle::Default {
            return asked;
        }
        match self.engine().setting("terminal.cursor").as_ref().and_then(|v| v.as_str()) {
            Some("bar") => CursorStyle::SteadyVerticalBar,
            Some("underline") => CursorStyle::SteadyUnderline,
            _ => CursorStyle::SteadyBlock,
        }
    }

    /// The bell should reach outside the window (`terminal.bell` = `alert`); asked once.
    pub fn take_bell_alert(&mut self) -> bool {
        std::mem::take(&mut self.term.alert)
    }

    /// Lines per step of the mouse wheel.
    pub fn terminal_scroll_step(&self) -> i64 {
        self.engine().setting("terminal.scroll_step").and_then(|v| v.as_i64()).unwrap_or(3)
    }

    /// Whether the cell of the view is marked.
    pub fn terminal_marked(&self, row: u16, col: u16) -> bool {
        let (Some((a, b)), Some(t)) = (self.term.marked, self.term.term.as_ref()) else { return false };
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let at = (t.top_line() + usize::from(row), col);
        a <= at && at <= b
    }

    pub fn terminal_has_mark(&self) -> bool {
        self.term.marked.is_some()
    }

    /// The marked text to the clipboard; the mark goes away.
    pub fn terminal_copy(&mut self) {
        if let (Some((a, b)), Some(t)) = (self.term.marked.take(), self.term.term.as_mut()) {
            let text = t.text(a, b);
            if !text.is_empty() {
                self.clipboard = Some(text);
            }
        }
    }

    /// The mouse over the terminal's cells. A program that asked for the mouse gets it, unless
    /// Shift is held; else the left button marks text (twice: a word), the right one copies the
    /// mark, and the wheel scrolls. `true`: a right click without a mark, the frontend pastes.
    pub fn terminal_mouse(&mut self, what: Mouse, row: u16, col: u16, mods: Mods) -> bool {
        let step = self.terminal_scroll_step();
        let copy_on_select = self.terminal_flag("terminal.copy_on_select");
        let Some(t) = self.term.term.as_mut() else { return false };
        let (mode, encoding) = (t.screen().mouse_protocol_mode(), t.screen().mouse_protocol_encoding());
        let held = self.term.program_button;
        if mode != MouseProtocolMode::None && (!mods.shift || held.is_some()) {
            // A move that stays in its cell is no news.
            if matches!(what, Mouse::Move(_)) && self.term.last_cell == Some((row, col)) {
                return false;
            }
            self.term.last_cell = Some((row, col));
            match what {
                Mouse::Down(b) => self.term.program_button = Some(b),
                Mouse::Up(_) => self.term.program_button = None,
                _ => {}
            }
            self.term.marked = None;
            if let Some(bytes) = mouse::encode(mode, encoding, what, row, col, (mods.shift, mods.alt, mods.ctrl)) {
                t.write(&bytes);
            }
            return false;
        }
        self.term.program_button = None;
        let at = (t.top_line() + usize::from(row), col);
        match what {
            Mouse::WheelUp | Mouse::WheelDown => {
                let up = what == Mouse::WheelUp;
                if t.screen().alternate_screen() {
                    // A full-screen program without the mouse (less, man): arrows, as xterm does.
                    let key = encode(Mods::NONE, TermCode::Key(if up { Key::Up } else { Key::Down }), t.screen().application_cursor());
                    t.write(&key.repeat(usize::try_from(step).unwrap_or(1)));
                } else {
                    self.terminal_scroll(if up { step } else { -step });
                }
            }
            Mouse::Down(Button::Left) => {
                let again = self.term.last_click.take().is_some_and(|(when, cell)| when.elapsed() < DOUBLE_CLICK && cell == at);
                if again {
                    let (first, last) = t.word_at(row, col);
                    self.term.marked = Some(((at.0, first), (at.0, last)));
                    self.term.pressed = None;
                } else {
                    self.term.last_click = Some((Instant::now(), at));
                    self.term.marked = None;
                    self.term.pressed = Some(at);
                }
            }
            Mouse::Move(Some(Button::Left)) => {
                if let Some(from) = self.term.pressed.filter(|from| *from != at || self.term.marked.is_some()) {
                    self.term.marked = Some((from, at));
                    self.term.last_click = None;
                }
            }
            Mouse::Up(Button::Left) => {
                self.term.pressed = None;
                if copy_on_select && let (Some((a, b)), Some(t)) = (self.term.marked, self.term.term.as_mut()) {
                    self.clipboard = Some(t.text(a, b)).filter(|s| !s.is_empty());
                }
            }
            Mouse::Down(Button::Right) => {
                if self.term.marked.is_none() {
                    return true;
                }
                self.terminal_copy();
            }
            _ => {}
        }
        false
    }

    /// The terminal to draw, while it shows.
    pub fn terminal(&self) -> Option<&Terminal> {
        self.term.term.as_ref().filter(|_| self.term.visible)
    }

    /// The terminal has the keys (no dialog or viewer is open above it).
    pub fn terminal_focused(&self) -> bool {
        self.term.visible && self.term.focused && !self.modal_open()
    }

    /// Something is open that owns the keyboard.
    pub fn modal_open(&self) -> bool {
        self.viewer.is_some()
            || self.picture.is_some()
            || self.show_keys
            || self.multi_rename.is_some()
            || self.dialog.is_some()
            || self.pending_decision().is_some()
    }

    /// The terminal covers the panels: Alt+Z, or a full-screen program runs in it.
    pub fn terminal_full(&self) -> bool {
        self.terminal().is_some_and(|t| self.term.full || self.term.fullscreen_apps && t.screen().alternate_screen())
    }

    /// The terminal's height in a window part `total` high, its title line of `title` included;
    /// 0 while it does not show.
    pub fn terminal_height(&self, total: f32, title: f32, row: f32) -> f32 {
        if self.terminal().is_none() {
            return 0.0;
        }
        if self.terminal_full() {
            return total;
        }
        let least = title + 2.0 * row;
        (total * self.term.height as f32 / 100.0).round().clamp(least.min(total), (total - 5.0 * row).max(least.min(total)))
    }

    /// The line above the terminal is dragged to make it `height` of `total` high.
    pub fn terminal_drag(&mut self, height: f32, total: f32) {
        if total > 0.0 {
            self.term.height = ((height / total * 100.0).round().max(0.0) as u64).clamp(HEIGHT.0, HEIGHT.1);
            self.term.full = false;
        }
    }

    pub fn terminal_height_save(&mut self) {
        let height = self.term.height;
        let _ = self.cmd("settings.set", json!({"key": "terminal.height", "value": height}));
        self.term.height = height;
    }

    /// A bell rang a moment ago.
    pub fn terminal_bell(&self) -> bool {
        self.term.bell.is_some_and(|at| at.elapsed() < BELL)
    }

    /// Gives the keys to the terminal or back to the panels.
    pub fn terminal_focus(&mut self, on: bool) {
        self.term.focused = on && self.term.visible;
        if self.term.focused {
            self.quick = None;
        }
    }

    /// Alt+T, Ctrl+O: opens the terminal, goes to it, or hides it; the shell lives on.
    pub(crate) fn toggle_terminal(&mut self) {
        if self.term.visible && (self.term.focused || self.terminal_full()) {
            self.term.visible = false;
            self.term.focused = false;
            self.term.full = false;
            return;
        }
        if self.term.term.is_none() && !self.start_terminal() {
            return;
        }
        self.term.visible = true;
        self.terminal_focus(true);
    }

    /// Ctrl+O (MC): hides the terminal or shows it with the keys, wherever they are now.
    pub(crate) fn show_terminal(&mut self) {
        self.term.focused = self.term.visible;
        self.toggle_terminal();
    }

    /// The command line needs the shell: started if there is none, shown, the keys stay.
    pub(crate) fn terminal_show_for_command(&mut self) -> bool {
        if self.term.term.is_none() && !self.start_terminal() {
            return false;
        }
        self.term.visible = true;
        true
    }

    /// Whether the shell waits at its prompt (and wrote nothing for `quiet`), and where it is.
    /// `None`: there is no shell.
    pub(crate) fn terminal_prompt(&self, quiet: Duration) -> Option<(bool, Option<std::path::PathBuf>)> {
        let t = self.term.term.as_ref()?;
        let waits = self.term.output.is_some_and(|at| at.elapsed() >= quiet) && !t.busy();
        Some((waits, t.shell_cwd()))
    }

    /// Gives the shell a line to run, in place of what may stand at its prompt.
    pub(crate) fn terminal_send(&mut self, line: &str) {
        if let Some(t) = self.term.term.as_mut() {
            t.scroll_to(0);
            t.write(format!("\x15{line}\r").as_bytes());
        }
    }

    fn start_terminal(&mut self) -> bool {
        let Some(helper) = self.terminal_helper.clone() else {
            self.status = Some("This program has no built-in terminal".into());
            return false;
        };
        let t = target(self.active());
        if let Err(e) = self.cmd("terminal.open", json!({"target": t})) {
            self.status = Some(e.message);
            return false;
        }
        let Some(l) = self.engine_mut().take_terminal() else { return false };
        let scrollback = self.engine().setting("terminal.scrollback").and_then(|v| v.as_u64()).unwrap_or(5000) as usize;
        let wake = self.engine().waker_fn();
        let o = Options { argv: l.argv, cwd: l.cwd, env: Vec::new(), helper, rows: 24, cols: 80, scrollback };
        match Terminal::spawn(o, Arc::new(move || wake())) {
            Ok(term) => {
                self.term.term = Some(term);
                self.status = None;
                true
            }
            Err(e) => {
                self.status = Some(format!("cannot start the terminal: {e}"));
                false
            }
        }
    }

    /// The frontend drew the terminal with this many rows and columns of text.
    pub fn terminal_size(&mut self, rows: u16, cols: u16) {
        if let Some(t) = self.term.term.as_mut() {
            let size = t.screen().size();
            t.resize(rows, cols);
            if t.screen().size() != size {
                // The lines are counted anew.
                self.term.marked = None;
                self.term.pressed = None;
            }
        }
    }

    pub(crate) fn pump_terminal(&mut self) -> bool {
        let had_bell = self.term.bell.is_some();
        if !self.terminal_bell() {
            self.term.bell = None;
        }
        let mut changed = had_bell && self.term.bell.is_none();
        if self.term.term.is_none() {
            return changed;
        }
        let follow = self.terminal_flag("terminal.scroll_on_output");
        let bell = self.engine().setting("terminal.bell").unwrap_or_default();
        let Some(t) = self.term.term.as_mut() else { return changed };
        let (kept, alternate) = (t.screen().scrollback_len(), t.screen().alternate_screen());
        let p = t.pump();
        // Cleared history or another screen: the marked lines are gone.
        if t.screen().scrollback_len() < kept || t.screen().alternate_screen() != alternate {
            self.term.marked = None;
            self.term.pressed = None;
        }
        if p.output && follow {
            t.scroll_to(0);
        }
        self.term.more = p.more;
        let running = t.busy();
        if p.output {
            self.term.output = Some(Instant::now());
        }
        changed |= p.output || running != self.term.running;
        self.term.running = running;
        if p.bell && bell != "off" {
            self.term.bell = Some(Instant::now());
            self.term.alert |= bell == "alert";
        }
        if p.exited {
            let height = self.term.height;
            let apps = self.term.fullscreen_apps;
            self.term = Pane { height, fullscreen_apps: apps, ..Pane::default() };
            self.status = Some("The shell in the terminal ended".into());
            changed = true;
        }
        changed
    }

    /// Output waits, the end is awaited or the bell still lights the frame.
    pub(crate) fn terminal_busy(&self) -> bool {
        self.term.more || self.term.bell.is_some()
    }

    /// Output waits already: draw the next frame right away.
    pub fn terminal_more(&self) -> bool {
        self.term.more
    }

    /// A program runs in the terminal (the shell does not wait at its prompt).
    pub fn terminal_running(&self) -> bool {
        self.term.running
    }

    /// Scrolls the history by `lines` (up is positive).
    pub fn terminal_scroll(&mut self, lines: i64) {
        if let Some(t) = self.term.term.as_mut() {
            let at = i64::try_from(t.screen().scrollback()).unwrap_or(0).saturating_add(lines).max(0);
            t.scroll_to(usize::try_from(at).unwrap_or(0));
        }
    }

    pub fn terminal_paste(&mut self, text: &str) {
        if let Some(t) = self.term.term.as_mut() {
            t.scroll_to(0);
            t.paste(text);
        }
    }

    /// One key while the terminal has the keys. The panels keep only what leads back to them and
    /// what changes the terminal itself; everything else is the program's.
    pub fn terminal_key(&mut self, mods: Mods, code: TermCode) {
        let key = match code {
            TermCode::Key(k) => k,
            TermCode::Char(c) => Key::Char(c.to_ascii_lowercase()),
        };
        // The person's keys count here too, but only for what leads back; with Ctrl or Alt held,
        // or a function key, so that typing never does.
        if mods.ctrl || mods.alt || matches!(key, Key::F(_)) {
            let busy = self.term.term.as_ref().is_some_and(Terminal::busy);
            match self.keymap.lookup(mods, key) {
                Some(Action::Terminal) => return self.toggle_terminal(),
                Some(Action::TerminalShow) if !busy => return self.toggle_terminal(),
                Some(Action::OnePanel) => return self.toggle_terminal_full(),
                Some(a @ (Action::TerminalTaller | Action::TerminalShorter)) => return self.act(a),
                _ => {}
            }
        }
        let Some(t) = self.term.term.as_mut() else { return };
        if mods == Mods::SHIFT && !t.screen().alternate_screen() {
            let page = i64::from(t.screen().size().0.get().saturating_sub(1).max(1));
            let by = match code {
                TermCode::Key(Key::PageUp) => Some(page),
                TermCode::Key(Key::PageDown) => Some(-page),
                TermCode::Key(Key::Home) => Some(i64::from(i32::MAX)),
                TermCode::Key(Key::End) => Some(-i64::from(i32::MAX)),
                _ => None,
            };
            if let Some(by) = by {
                return self.terminal_scroll(by);
            }
        }
        let bytes = encode(mods, code, t.screen().application_cursor());
        if !bytes.is_empty() {
            t.write(&bytes);
            self.term.marked = None;
            if self.terminal_flag("terminal.scroll_on_key")
                && let Some(t) = self.term.term.as_mut()
            {
                t.scroll_to(0);
            }
        }
    }

    pub(crate) fn toggle_terminal_full(&mut self) {
        self.term.full = !self.term.full;
    }

    pub(crate) fn terminal_resize_step(&mut self, taller: bool) {
        if self.terminal().is_none() {
            return;
        }
        let h = self.term.height;
        self.term.height = if taller { h + STEP } else { h.saturating_sub(STEP) }.clamp(HEIGHT.0, HEIGHT.1);
        self.term.full = false;
        self.terminal_height_save();
    }

    /// Quits, or asks first while a program runs in the terminal.
    pub(crate) fn quit(&mut self) {
        let running = self.term.term.as_ref().is_some_and(Terminal::busy);
        let ask = self.engine().setting("terminal.confirm_close").and_then(|v| v.as_bool()).unwrap_or(true);
        if running && ask {
            self.dialog = Some(Dialog::QuitRunning);
        } else {
            self.quit_requested = true;
        }
    }

    /// The window is about to close; `false`: not yet, the user is asked.
    pub fn close_requested(&mut self) -> bool {
        if self.dialog != Some(Dialog::QuitRunning) {
            self.quit();
        }
        self.quit_requested
    }

    pub(crate) fn close_terminal(&mut self) {
        if let Some(t) = self.term.term.take() {
            t.close(LAST_MOMENT);
        }
    }
}

/// What a key sends, as xterm does. `app_cursor`: the program asked for the other arrow codes.
pub fn encode(mods: Mods, code: TermCode, app_cursor: bool) -> Vec<u8> {
    let m = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
    let alt = |bytes: &[u8]| if mods.alt { [b"\x1b", bytes].concat() } else { bytes.to_vec() };
    // Arrows, Home, End and F1–F4 by a final letter; the rest by a number and `~`.
    let letter = |c: char, ss3: bool| match (m, ss3) {
        (1, true) => format!("\x1bO{c}"),
        (1, false) => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{m}{c}"),
    };
    let number = |n: u8| if m == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{m}~") };
    let c = match code {
        TermCode::Char(c) => c,
        TermCode::Key(k) => {
            let s = match k {
                Key::Up => letter('A', app_cursor),
                Key::Down => letter('B', app_cursor),
                Key::Right => letter('C', app_cursor),
                Key::Left => letter('D', app_cursor),
                Key::Home => letter('H', app_cursor),
                Key::End => letter('F', app_cursor),
                Key::F(n @ 1..=4) => letter(char::from(b'P' + n - 1), true),
                Key::Insert => number(2),
                Key::Delete => number(3),
                Key::PageUp => number(5),
                Key::PageDown => number(6),
                Key::F(n @ 5..=12) => number([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
                Key::F(_) => return Vec::new(),
                Key::Enter => return alt(b"\r"),
                Key::Escape => return alt(b"\x1b"),
                Key::Tab if mods.shift => return b"\x1b[Z".to_vec(),
                Key::Tab => return alt(b"\t"),
                Key::Backspace => return alt(if mods.ctrl { b"\x08" } else { b"\x7f" }),
                Key::Space => return encode(mods, TermCode::Char(' '), app_cursor),
                Key::Plus => return encode(mods, TermCode::Char('+'), app_cursor),
                Key::Minus => return encode(mods, TermCode::Char('-'), app_cursor),
                Key::NumpadMultiply => return encode(mods, TermCode::Char('*'), app_cursor),
                Key::Char(c) => return encode(mods, TermCode::Char(c), app_cursor),
            };
            return s.into_bytes();
        }
    };
    if mods.ctrl {
        let code = match c.to_ascii_lowercase() {
            l @ 'a'..='z' => l as u8 - b'a' + 1,
            ' ' | '@' | '2' => 0,
            '[' | '3' => 27,
            '\\' | '4' => 28,
            ']' | '5' => 29,
            '^' | '6' => 30,
            '_' | '/' | '-' | '7' => 31,
            '?' | '8' => 127,
            other => return alt(other.encode_utf8(&mut [0; 4]).as_bytes()),
        };
        return alt(&[code]);
    }
    alt(c.encode_utf8(&mut [0; 4]).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(mods: Mods, code: TermCode) -> String {
        String::from_utf8(encode(mods, code, false)).unwrap().replace('\x1b', "^")
    }

    #[test]
    fn keys_send_what_xterm_sends() {
        const N: Mods = Mods::NONE;
        for (mods, key, want) in [
            (N, Key::Up, "^[A"),
            (Mods::CTRL, Key::Right, "^[1;5C"),
            (Mods::SHIFT, Key::Home, "^[1;2H"),
            (Mods::ALT, Key::Left, "^[1;3D"),
            (N, Key::F(1), "^OP"),
            (Mods::SHIFT, Key::F(3), "^[1;2R"),
            (N, Key::F(5), "^[15~"),
            (N, Key::F(12), "^[24~"),
            (Mods::CTRL, Key::F(5), "^[15;5~"),
            (N, Key::Delete, "^[3~"),
            (Mods::CTRL, Key::PageUp, "^[5;5~"),
            (N, Key::Enter, "\r"),
            (Mods::ALT, Key::Enter, "^\r"),
            (N, Key::Tab, "\t"),
            (Mods::SHIFT, Key::Tab, "^[Z"),
            (N, Key::Backspace, "\x7f"),
            (N, Key::Escape, "^"),
        ] {
            assert_eq!(s(mods, TermCode::Key(key)), want, "{mods:?} {key:?}");
        }
        for (mods, c, want) in [
            (N, 'ř', "ř"),
            (Mods::CTRL, 'c', "\x03"),
            (Mods::CTRL, '[', "^"),
            (Mods::CTRL, '\\', "\x1c"),
            (Mods::CTRL, ' ', "\0"),
            (Mods::ALT, '.', "^."),
            (Mods { ctrl: true, alt: true, shift: false }, 'x', "^\x18"),
        ] {
            assert_eq!(s(mods, TermCode::Char(c)), want, "{mods:?} {c:?}");
        }
        assert_eq!(encode(N, TermCode::Key(Key::Up), true), b"\x1bOA");
        assert_eq!(encode(Mods::CTRL, TermCode::Key(Key::Up), true), b"\x1b[1;5A");
    }
}
