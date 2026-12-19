//! The command line under the panels (D-48, T3). Typing goes into it; Enter gives it to the shell
//! of the built-in terminal, which first goes to the active panel's directory. FileCraft composes
//! no command: the shell gets the user's own text, and names quoted by [`quote`].

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use filecraft_model::Location;
use serde_json::json;

use crate::keys::KEYMAP;
use crate::state::{Frontend, target};
use crate::{Input, Key, Mods};

/// How long a shell may take to start, and to go to a directory.
const PATIENCE: Duration = Duration::from_secs(3);
/// A prompt is ready when nothing was written for this long.
const QUIET: Duration = Duration::from_millis(20);
/// A command that was not seen running after this long is over already.
const BRIEF: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Waits for the shell's prompt.
    Prompt,
    /// Told the shell to go to the panel's directory.
    Going,
    /// The command was given to the shell; whether it was seen running.
    Given(bool),
}

struct Job {
    command: String,
    dir: PathBuf,
    stage: Stage,
    since: Instant,
    /// The terminal got the keys for this command and gives them back after it.
    focused: bool,
}

#[derive(Default)]
pub(crate) struct CommandLine {
    text: String,
    /// In characters.
    cursor: usize,
    enabled: bool,
    history: Vec<String>,
    loaded: bool,
    /// The entry of the history shown, and what was being typed before.
    at: Option<usize>,
    draft: String,
    job: Option<Job>,
    /// Where the shell was when it last waited at its prompt.
    shell_dir: Option<PathBuf>,
}

/// What the frontends draw.
pub struct CommandLineView<'a> {
    pub place: String,
    pub text: &'a str,
    /// In characters.
    pub cursor: usize,
}

/// `bytes` (a name or path) so that a shell takes it as one word that is exactly them.
pub fn quote(bytes: &[u8]) -> String {
    let safe = |b: &u8| b.is_ascii_alphanumeric() || b"_./,:=@%+-".contains(b);
    // A leading dash would be an option to most commands.
    let dash = if bytes.first() == Some(&b'-') { "./" } else { "" };
    match std::str::from_utf8(bytes) {
        Ok(s) if !s.is_empty() && bytes.iter().all(safe) => format!("{dash}{s}"),
        Ok(s) if !s.chars().any(char::is_control) => format!("{dash}'{}'", s.replace('\'', r"'\''")),
        _ => {
            let mut out = format!("{dash}$'");
            for &b in bytes {
                if safe(&b) || b == b' ' {
                    out.push(char::from(b));
                } else {
                    out.push_str(&format!("\\x{b:02x}"));
                }
            }
            out.push('\'');
            out
        }
    }
}

/// Typed or pasted text as one line: ends of lines become spaces, other controls go.
fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).filter(|c| !c.is_control()).collect()
}

impl Frontend {
    pub(crate) fn sync_command_line(&mut self) {
        self.line.enabled = self.engine().setting("commandline.enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    }

    /// There is a command line: switched on, and this session may start programs.
    pub fn command_line_on(&self) -> bool {
        self.line.enabled && self.terminal_helper.is_some() && self.engine().can_launch() && self.review().is_none()
    }

    pub fn command_line(&self) -> Option<CommandLineView<'_>> {
        if !self.command_line_on() || self.terminal_full() {
            return None;
        }
        let place = self.tab(self.active()).location.as_ref().map(|l| self.engine().display_location(l)).unwrap_or_default();
        Some(CommandLineView { place, text: &self.line.text, cursor: self.line.cursor })
    }

    /// Replaces the text of the command line; the cursor goes to its end.
    pub fn command_line_set(&mut self, text: &str) {
        self.line.text = one_line(text);
        self.line.cursor = self.line.text.chars().count();
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.line.text.char_indices().nth(chars).map_or(self.line.text.len(), |(i, _)| i)
    }

    fn insert(&mut self, text: &str) {
        let text = one_line(text);
        let at = self.byte_at(self.line.cursor);
        self.line.text.insert_str(at, &text);
        self.line.cursor += text.chars().count();
        self.line.at = None;
    }

    /// Removes the characters `from..to`.
    fn cut(&mut self, from: usize, to: usize) {
        let (a, b) = (self.byte_at(from), self.byte_at(to));
        self.line.text.replace_range(a..b, "");
        self.line.cursor = from;
        self.line.at = None;
    }

    /// Text and editing keys; `true` when the input was the command line's. With an empty line
    /// only text that begins a command is taken, everything else is the panels'.
    pub(crate) fn command_line_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        if !self.command_line_on() {
            return false;
        }
        let empty = self.line.text.is_empty();
        let typed = input.take_text(&mut |t| !empty || !t.starts_with([' ', '+', '-', '*']));
        if !typed.is_empty() {
            self.insert(&typed);
            return true;
        }
        if empty {
            return false;
        }
        // Delete and Shift+Delete never reach a file while there is text.
        let len = self.line.text.chars().count();
        let at = self.line.cursor;
        if input.consume(N, Key::Delete) {
            if at < len {
                self.cut(at, at + 1);
            }
            return true;
        }
        if input.consume(Mods::CTRL, Key::Char('w')) {
            let before: Vec<char> = self.line.text.chars().take(at).collect();
            let word = before.iter().rposition(|c| *c != ' ').and_then(|e| before[..e].iter().rposition(|c| *c == ' ')).map_or(0, |i| i + 1);
            self.cut(word, at);
            return true;
        }
        // Alt+Left, Alt+Enter, Shift+Enter… keep their meaning: a plain pattern would take them too.
        let held = |b: &&crate::Binding| b.mods != N && matches!(b.key, Key::Left | Key::Right | Key::Enter);
        if let Some(action) = KEYMAP.iter().filter(held).find(|b| input.consume(b.mods, b.key)).map(|b| b.action) {
            self.act(action);
            return true;
        }
        if input.consume(N, Key::Backspace) {
            if at > 0 {
                self.cut(at - 1, at);
            }
        } else if input.consume(N, Key::Left) {
            self.line.cursor = at.saturating_sub(1);
        } else if input.consume(N, Key::Right) {
            self.line.cursor = (at + 1).min(len);
        } else if input.consume(N, Key::Home) {
            self.line.cursor = 0;
        } else if input.consume(N, Key::End) {
            self.line.cursor = len;
        } else if input.consume(N, Key::Escape) {
            self.command_line_set("");
            self.line.at = None;
        } else if input.consume(N, Key::Enter) {
            self.command_line_run();
        } else {
            return false;
        }
        true
    }

    /// Alt+Enter: the selected names, or the one under the cursor; Alt+A: the panel's path.
    pub(crate) fn command_line_insert(&mut self, path: bool) {
        if !self.command_line_on() {
            return;
        }
        let side = self.active();
        let words: Vec<String> = if path {
            match &self.tab(side).location {
                Some(Location::Local(raw)) => vec![quote(raw.as_bytes())],
                _ => return self.no_place(),
            }
        } else {
            let selected = self.tab(side).selected();
            let names = if selected.is_empty() { self.cursor_entry().into_iter().collect() } else { selected };
            names.iter().map(|e| quote(e.name.as_bytes())).collect()
        };
        let before = self.line.text.chars().take(self.line.cursor).last();
        let gap = if before.is_some_and(|c| c != ' ' && c != '/' && c != '=') { " " } else { "" };
        self.insert(&format!("{gap}{} ", words.join(" ")));
    }

    fn no_place(&mut self) {
        self.status = Some("Commands run only in a directory on disk, not in an archive or a Git mount".into());
    }

    fn command_line_run(&mut self) {
        let Some(Location::Local(raw)) = self.tab(self.active()).location.clone() else { return self.no_place() };
        if self.line.job.is_some() || self.terminal_running() {
            self.status = Some("A program still runs in the terminal; Alt+T goes to it".into());
            return;
        }
        if !self.terminal_show_for_command() {
            return;
        }
        let command = std::mem::take(&mut self.line.text);
        self.line.cursor = 0;
        self.line.at = None;
        self.remember(&command);
        self.status = None;
        let dir = filecraft_platform::raw_to_path(&raw);
        self.line.job = Some(Job { command, dir, stage: Stage::Prompt, since: Instant::now(), focused: false });
        self.pump_command_line();
    }

    /// Puts the command back for the user to correct or to try again.
    fn give_back(&mut self, job: Job, why: String) {
        if self.line.text.is_empty() {
            self.command_line_set(&job.command);
        }
        self.status = Some(why);
    }

    /// Leads the current command through its stages and follows the shell's `cd`.
    pub(crate) fn pump_command_line(&mut self) {
        let Some((waits, dir)) = self.terminal_prompt(QUIET) else {
            if let Some(job) = self.line.job.take() {
                self.give_back(job, "The shell in the terminal ended".into());
            }
            self.line.shell_dir = None;
            return;
        };
        let Some(mut job) = self.line.job.take() else {
            if waits && let Some(dir) = dir {
                self.follow_shell(dir);
            }
            return;
        };
        let late = job.since.elapsed() > PATIENCE;
        let there = |d: &Option<PathBuf>| d.as_deref().is_some_and(|d| filecraft_platform::same_dir(d, &job.dir));
        let mut give = false;
        match job.stage {
            Stage::Prompt if waits => {
                let follow = self.engine().setting("terminal.follow_panel").and_then(|v| v.as_bool()).unwrap_or(true);
                if !follow || there(&dir) {
                    give = true;
                } else {
                    // The space keeps it out of the shell's history (where that is set up).
                    self.terminal_send(&format!(" cd -- {}", quote(job.dir.as_os_str().as_encoded_bytes())));
                    (job.stage, job.since) = (Stage::Going, Instant::now());
                }
            }
            Stage::Going if waits && there(&dir) => give = true,
            Stage::Prompt | Stage::Going if late => {
                let place = job.dir.display().to_string();
                return self.give_back(job, format!("The shell did not go to {place}; the command was not run"));
            }
            Stage::Prompt | Stage::Going => {}
            Stage::Given(seen) => {
                let running = self.terminal_running();
                if running {
                    job.stage = Stage::Given(true);
                    let wanted = self.engine().setting("terminal.focus_running").and_then(|v| v.as_bool()).unwrap_or(true);
                    // Not for a blink: what is typed right after Enter is the next command.
                    if wanted && !job.focused && job.since.elapsed() > QUIET {
                        job.focused = true;
                        self.terminal_focus(true);
                    }
                } else if waits && (seen || job.since.elapsed() > BRIEF) {
                    if job.focused {
                        self.terminal_focus(false);
                    }
                    if let Some(dir) = dir {
                        self.follow_shell(dir);
                    }
                    return;
                }
            }
        }
        if give {
            self.line.shell_dir = dir;
            self.terminal_send(&job.command);
            (job.stage, job.since) = (Stage::Given(false), Instant::now());
        }
        self.line.job = Some(job);
    }

    /// The shell went elsewhere (`cd`, an alias, `pushd`…): the active panel goes there too.
    fn follow_shell(&mut self, dir: PathBuf) {
        if self.line.shell_dir.as_ref() == Some(&dir) {
            return;
        }
        let first = self.line.shell_dir.is_none();
        let follow = self.engine().setting("terminal.follow_shell").and_then(|v| v.as_bool()).unwrap_or(true);
        let side = self.active();
        let here = match &self.tab(side).location {
            Some(Location::Local(raw)) => filecraft_platform::same_dir(&filecraft_platform::raw_to_path(raw), &dir),
            _ => false,
        };
        if follow && !first && !here {
            let loc = Location::Local(filecraft_platform::path_to_raw(Path::new(&dir)));
            self.run("nav.goto", json!({"target": target(side), "location": loc.to_json()}));
        }
        self.line.shell_dir = Some(dir);
    }

    /// A command is being given to the shell: look again soon. (While it runs, output and the
    /// shell's return wake the host.)
    pub(crate) fn command_line_busy(&self) -> bool {
        self.line.job.is_some() && !self.terminal_running() || self.line.job.as_ref().is_some_and(|j| !j.focused && j.since.elapsed() < BRIEF)
    }

    // --- history ---------------------------------------------------------------------------

    fn load_history(&mut self) {
        if !self.line.loaded {
            self.line.loaded = true;
            self.line.history = self.engine().command_history();
        }
    }

    fn remember(&mut self, command: &str) {
        self.load_history();
        let most = self.engine().setting("commandline.history").and_then(|v| v.as_u64()).unwrap_or(1000) as usize;
        if command.starts_with(' ') || command.trim().is_empty() || self.line.history.last().is_some_and(|l| l == command) {
            return;
        }
        self.line.history.push(command.to_owned());
        let extra = self.line.history.len().saturating_sub(most);
        self.line.history.drain(..extra);
        let history = self.line.history.clone();
        if let Err(e) = self.engine().save_command_history(&history) {
            self.status = Some(e.message);
        }
    }

    /// Alt+P / Alt+N: the commands before and after.
    pub(crate) fn command_line_history(&mut self, back: bool) {
        if !self.command_line_on() {
            return;
        }
        self.load_history();
        let n = self.line.history.len();
        let at = match (self.line.at, back) {
            (None, true) if n > 0 => {
                self.line.draft = self.line.text.clone();
                Some(n - 1)
            }
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < n => Some(i + 1),
            (Some(_), false) => {
                let draft = std::mem::take(&mut self.line.draft);
                self.command_line_set(&draft);
                None
            }
            (None, _) => return,
        };
        if let Some(i) = at {
            let text = self.line.history[i].clone();
            self.command_line_set(&text);
        }
        self.line.at = at;
    }
}

#[cfg(test)]
mod tests {
    use super::{one_line, quote};

    #[test]
    fn names_become_one_word() {
        for (name, want) in [
            (&b"plain-1.txt"[..], "plain-1.txt"),
            (b"two words", "'two words'"),
            (b"it's", r"'it'\''s'"),
            (b"-rf", "./-rf"),
            (b"-a b", "./'-a b'"),
            (b"~", "'~'"),
            (b"", "''"),
            (b"a\nb", r"$'a\x0ab'"),
            (b"\xff1", r"$'\xff1'"),
            ("ž!".as_bytes(), "'ž!'"),
        ] {
            assert_eq!(quote(name), want);
        }
        assert_eq!(one_line("a\r\nb\tc\x1bd\n"), "a b cd ");
    }
}
