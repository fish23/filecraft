//! The settings dialogs both frontends share: rows with a switch, a choice, a number or a
//! command; nothing changes before Enter. Tools → Terminal… (T4) and Tools → Associations…
//! (FC-OPEN-02, D-49: one program for each of five groups of files).

use serde_json::{Value, json};

use crate::state::{Dialog, Frontend};
use crate::{Input, Key, Mods};

/// How a row is changed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Control {
    Switch,
    Choice(&'static [&'static str]),
    /// From, to, step of Left and Right.
    Number(u64, u64, u64),
    /// A program and its arguments, split without a shell.
    Command,
}

#[derive(Clone, PartialEq, Debug)]
pub struct SettingRow {
    pub key: &'static str,
    pub label: &'static str,
    pub control: Control,
    /// What the row shows and edits: `on`/`off`, the choice, the number or the command.
    pub value: String,
    before: String,
}

type Spec = (&'static str, &'static str, Control);

const TERMINAL: &[Spec] = &[
    ("terminal.shell", "Shell (empty: yours)", Control::Command),
    ("terminal.bell", "Bell", Control::Choice(&["off", "visual", "alert"])),
    ("terminal.cursor", "Cursor", Control::Choice(&["block", "bar", "underline"])),
    ("terminal.scrollback", "Lines of history (new terminal)", Control::Number(0, 100_000, 1000)),
    ("terminal.scroll_step", "Lines per wheel step", Control::Number(1, 20, 1)),
    ("terminal.scroll_on_output", "Output scrolls to the end", Control::Switch),
    ("terminal.scroll_on_key", "A key scrolls to the end", Control::Switch),
    ("terminal.copy_on_select", "Marked text is copied at once", Control::Switch),
    ("terminal.font_size", "Font size (window only)", Control::Number(8, 32, 1)),
    ("terminal.height", "Height, % of the window", Control::Number(10, 90, 5)),
    ("terminal.fullscreen_apps", "vim, htop… take the whole window", Control::Switch),
    ("terminal.focus_running", "A running command gets the keys", Control::Switch),
    ("terminal.follow_panel", "A command runs in the panel's directory", Control::Switch),
    ("terminal.follow_shell", "The panel follows cd in the shell", Control::Switch),
    ("terminal.confirm_close", "Ask before quitting a running program", Control::Switch),
    ("commandline.enabled", "Command line (off: typing searches)", Control::Switch),
    ("commandline.history", "Commands remembered (0: none)", Control::Number(0, 10_000, 100)),
];

const GENERAL: &[Spec] = &[
    ("session.restore", "Open the last places at start", Control::Switch),
    ("view.show_hidden", "New tabs show hidden files", Control::Switch),
    ("open.confirm_execute", "Ask before Enter runs a program", Control::Switch),
    ("editor", "Editor for F4 (empty: usual one)", Control::Command),
    ("archives.max_depth", "Archives inside archives, levels", Control::Number(1, 10, 1)),
    ("terminal.always_tui", "In a terminal start the terminal version", Control::Switch),
    ("terminal.program", "External terminal (empty: usual one)", Control::Command),
    ("renderer", "Window drawn by (next start)", Control::Choice(&["auto", "hw", "soft"])),
    ("log.level", "Local log keeps", Control::Choice(&["off", "error", "warn", "info", "debug"])),
];

const ASSOCIATIONS: &[Spec] = &[
    ("open.documents", "Documents", Control::Command),
    ("open.source", "Source code", Control::Command),
    ("open.images", "Images", Control::Command),
    ("open.audio", "Audio", Control::Command),
    ("open.video", "Video", Control::Command),
];

pub const ASSOCIATIONS_HELP: &str = "The program Enter opens each kind of file with; empty: the system's choice. %f is the file, else it goes last.";
pub const KEYS_HELP: &str = "Up/Down row · Space or Left/Right change · type a number or a command";

fn shown(control: Control, v: &Value) -> String {
    match control {
        Control::Switch => if v == true { "on" } else { "off" }.to_owned(),
        Control::Choice(_) => v.as_str().unwrap_or_default().to_owned(),
        Control::Number(..) => v.to_string(),
        Control::Command => {
            let words: Vec<&str> = v.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            filecraft_engine::join_command(&words)
        }
    }
}

impl SettingRow {
    fn parsed(&self) -> Option<Value> {
        Some(match self.control {
            Control::Switch => json!(self.value == "on"),
            Control::Choice(_) => json!(self.value),
            Control::Number(min, max, _) => json!(self.value.trim().parse::<u64>().ok().filter(|n| (min..=max).contains(n))?),
            Control::Command => json!(filecraft_engine::split_command(&self.value)),
        })
    }

    pub fn typed(&self) -> bool {
        matches!(self.control, Control::Number(..) | Control::Command)
    }

    /// Space, Left and Right, or a click.
    pub fn step(&mut self, forward: bool) {
        match self.control {
            Control::Switch => self.value = if self.value == "on" { "off" } else { "on" }.into(),
            Control::Choice(all) => {
                let at = all.iter().position(|c| *c == self.value).unwrap_or(0);
                self.value = all[(at + if forward { 1 } else { all.len() - 1 }) % all.len()].into();
            }
            Control::Number(min, max, step) => {
                let n = self.value.trim().parse::<u64>().unwrap_or(min);
                self.value = if forward { n.saturating_add(step) } else { n.saturating_sub(step) }.clamp(min, max).to_string();
            }
            Control::Command => {}
        }
    }
}

impl Frontend {
    pub(crate) fn general_settings_dialog(&mut self) {
        self.open_settings("Settings", GENERAL);
    }

    pub(crate) fn terminal_settings_dialog(&mut self) {
        self.open_settings("Terminal", TERMINAL);
    }

    pub(crate) fn associations_dialog(&mut self) {
        self.open_settings("Associations", ASSOCIATIONS);
    }

    fn open_settings(&mut self, title: &'static str, specs: &[Spec]) {
        let rows = specs
            .iter()
            .map(|(key, label, control)| {
                let value = shown(*control, &self.engine().setting(key).unwrap_or_default());
                SettingRow { key, label, control: *control, before: value.clone(), value }
            })
            .collect();
        self.dialog = Some(Dialog::Settings { title, cursor: 0, rows, error: None });
    }

    pub(crate) fn settings_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        let Some(Dialog::Settings { cursor, rows, .. }) = self.dialog.as_mut() else { return false };
        let last = rows.len().saturating_sub(1);
        let row = &mut rows[*cursor];
        let text = row.control == Control::Command;
        if input.consume(N, Key::Up) || input.consume(Mods::SHIFT, Key::Tab) {
            *cursor = cursor.checked_sub(1).unwrap_or(last);
        } else if input.consume(N, Key::Down) || input.consume(N, Key::Tab) {
            *cursor = if *cursor >= last { 0 } else { *cursor + 1 };
        } else if !text && input.consume(N, Key::Left) {
            row.step(false);
        } else if !text && input.consume(N, Key::Right) || !row.typed() && input.consume(N, Key::Space) {
            row.step(true);
        } else {
            return false;
        }
        input.discard_text();
        true
    }

    /// Enter: every row is checked first, then the changed ones are saved.
    pub(crate) fn settings_save(&mut self, title: &'static str, mut rows: Vec<SettingRow>) {
        if let Some(bad) = rows.iter().position(|r| r.parsed().is_none()) {
            let error = match rows[bad].control {
                Control::Number(min, max, _) => format!("{}: a number from {min} to {max}", rows[bad].label),
                _ => format!("{}: not valid", rows[bad].label),
            };
            self.dialog = Some(Dialog::Settings { title, cursor: bad, rows, error: Some(error) });
            return;
        }
        for i in 0..rows.len() {
            if rows[i].value == rows[i].before {
                continue;
            }
            let Some(value) = rows[i].parsed() else { continue };
            if let Err(e) = self.cmd("settings.set", json!({"key": rows[i].key, "value": value})) {
                self.dialog = Some(Dialog::Settings { title, cursor: i, rows, error: Some(e.message) });
                return;
            }
            rows[i].before = rows[i].value.clone();
        }
    }
}
