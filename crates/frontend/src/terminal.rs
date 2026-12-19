//! The built-in terminal under the panels (D-48): when it shows, who has the keys, how high it
//! is, and what bytes a key sends. The frontends draw [`Frontend::terminal`]'s screen and hand
//! over keys they translated to [`TermCode`]s.

use std::sync::Arc;
use std::time::{Duration, Instant};

use filecraft_terminal::{Options, Terminal};
use serde_json::json;

use crate::state::{Dialog, Frontend, target};
use crate::{Action, Key, Mods};

/// Bounds and step of `terminal.height` in per cent.
const HEIGHT: (u64, u64) = (10, 90);
const STEP: u64 = 5;
/// How long the frame lights up for a bell.
const BELL: Duration = Duration::from_millis(250);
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
    /// The last output; none yet: the shell still starts.
    output: Option<Instant>,
}

impl Frontend {
    pub(crate) fn sync_terminal(&mut self) {
        let setting = |fe: &Frontend, key: &str| fe.engine().setting(key).unwrap_or_default();
        self.term.height = setting(self, "terminal.height").as_u64().unwrap_or(35);
        self.term.fullscreen_apps = setting(self, "terminal.fullscreen_apps").as_bool().unwrap_or(true);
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
            t.resize(rows, cols);
        }
    }

    pub(crate) fn pump_terminal(&mut self) -> bool {
        let had_bell = self.term.bell.is_some();
        if !self.terminal_bell() {
            self.term.bell = None;
        }
        let mut changed = had_bell && self.term.bell.is_none();
        let Some(t) = self.term.term.as_mut() else { return changed };
        let p = t.pump();
        self.term.more = p.more;
        let running = t.busy();
        if p.output {
            self.term.output = Some(Instant::now());
        }
        changed |= p.output || running != self.term.running;
        self.term.running = running;
        if p.bell {
            self.term.bell = Some(Instant::now());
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
        let is = |c: char| matches!(code, TermCode::Char(x) | TermCode::Key(Key::Char(x)) if x.eq_ignore_ascii_case(&c));
        if mods.alt && !mods.ctrl && is('t') || mods.ctrl && !mods.alt && is('o') && !self.term.term.as_ref().is_some_and(Terminal::busy) {
            return self.toggle_terminal();
        }
        if mods.alt && !mods.ctrl && is('z') {
            return self.toggle_terminal_full();
        }
        if mods.alt && mods.shift && !mods.ctrl && matches!(code, TermCode::Key(Key::Up | Key::Down)) {
            return self.act(if code == TermCode::Key(Key::Up) { Action::TerminalTaller } else { Action::TerminalShorter });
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
            t.scroll_to(0);
            t.write(&bytes);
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
