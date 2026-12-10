//! The FileCraft egui frontend (FC.04, M1). Presentation state only (FC-ARC-10): everything
//! that changes files or panels goes through engine commands, exactly as CLI/MCP would send them.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use egui::{Align, Color32, Key, Modifiers, RichText, Sense, Ui};
use filecraft_engine::Engine;
use filecraft_model::{CommandEnvelope, Entry, EntryKind, FcError, Location, RawPath, ResponseEnvelope, put_raw_field};
use serde_json::{Map, Value, json};

/// Largest file the M1 viewer loads (the streaming viewer comes in FC.07).
pub const VIEWER_LIMIT: u64 = 16 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Brief,
    Full,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    Transfer { moving: bool, dest: String, background: bool },
    Mkdir { name: String },
    Rename { from: RawPath, name: String },
    Remove { permanent: bool, what: String },
}

/// Viewer loader result: the bytes and whether the file was longer than [`VIEWER_LIMIT`].
type LoadResult = Result<(Vec<u8>, bool), String>;

pub struct Viewer {
    pub title: String,
    pub lines: Vec<String>,
    pub truncated: bool,
    pub error: Option<String>,
    rx: Option<mpsc::Receiver<LoadResult>>,
}

pub struct App {
    engine: Engine,
    next_request: u64,
    pub view_mode: [ViewMode; 2],
    /// Quick search buffer (TC: type letters to jump).
    pub quick: Option<String>,
    pub dialog: Option<Dialog>,
    pub viewer: Option<Viewer>,
    /// Last error or notice, shown in the status line.
    pub status: Option<String>,
    /// Cached `operation.list`, refreshed after every pump.
    pub operations: Vec<Value>,
    apply_to_rest: bool,
    /// The last answered decision: the cached operation list can still show it until the worker
    /// picks the answer up, and it must not be offered (or answered) twice.
    answered: Option<(u64, u64)>,
    pub quit_requested: bool,
    scroll_to_cursor: bool,
}

fn side_name(i: usize) -> &'static str {
    if i == 0 { "left" } else { "right" }
}

fn target(i: usize) -> Value {
    json!({"panel": side_name(i)})
}

pub fn format_size(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out
}

/// `YYYY-MM-DD HH:MM` in UTC (local time zones arrive with the settings stage).
pub fn format_time(ns: i128) -> String {
    let secs = i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

fn split_ext(name: &str, kind: EntryKind) -> (&str, &str) {
    if kind == EntryKind::Dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

impl App {
    pub fn new(engine: Engine) -> App {
        App {
            engine,
            next_request: 1,
            view_mode: [ViewMode::Full; 2],
            quick: None,
            dialog: None,
            viewer: None,
            status: None,
            operations: Vec::new(),
            apply_to_rest: false,
            answered: None,
            quit_requested: false,
            scroll_to_cursor: true,
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    /// Opens both panels (left, right) at the given directories.
    pub fn open(&mut self, left: &Path, right: &Path) {
        for (i, dir) in [left, right].into_iter().enumerate() {
            let loc = Location::Local(filecraft_platform::path_to_raw(dir));
            self.run("nav.goto", json!({"target": target(i), "location": loc.to_json()}));
        }
    }

    /// One command, as a CLI or MCP client would send it.
    pub fn cmd(&mut self, command: &str, params: Value) -> Result<Value, FcError> {
        self.cmd_raw(command, params)
    }

    fn cmd_raw(&mut self, command: &str, params: Value) -> Result<Value, FcError> {
        let env = CommandEnvelope { request_id: format!("gui{}", self.next_request), command: command.to_owned(), params };
        self.next_request += 1;
        match self.engine.execute(&env) {
            ResponseEnvelope::Ok { data, .. } => Ok(data),
            ResponseEnvelope::Accepted { operation_id, .. } => Ok(json!({"operation_id": operation_id})),
            ResponseEnvelope::Error { error, .. } => Err(error),
        }
    }

    /// Runs a command; an error goes to the status line.
    fn run(&mut self, command: &str, params: Value) {
        let r = self.cmd_raw(command, params);
        self.report(r);
    }

    fn report(&mut self, r: Result<Value, FcError>) {
        if let Err(e) = r {
            self.status = Some(e.message);
        }
    }

    /// Applies background results. Returns true when anything changed (the host repaints).
    pub fn pump(&mut self) -> bool {
        let events = self.engine.pump();
        for ev in &events {
            if ev["event"] == "notice"
                && let Some(m) = ev["message"].as_str()
            {
                self.status = Some(m.to_owned());
            }
        }
        let ops = self.cmd_raw("operation.list", json!({})).ok().and_then(|v| v["operations"].as_array().cloned()).unwrap_or_default();
        let ops_changed = ops != self.operations;
        self.operations = ops;
        let viewer_changed = self.poll_viewer();
        for side in 0..2 {
            let tab = self.tab(side);
            if tab.cursor.is_none() && tab.pending.is_none() && !tab.entries.is_empty() {
                self.run("cursor.move", json!({"target": target(side), "to": "first"}));
            }
        }
        !events.is_empty() || ops_changed || viewer_changed
    }

    /// True while something runs in the background (copy, viewer load).
    pub fn busy(&self) -> bool {
        self.operations.iter().any(|o| !matches!(o["state"].as_str(), Some("completed" | "failed" | "cancelled" | "partial")))
            || self.viewer.as_ref().is_some_and(|v| v.rx.is_some())
    }

    fn active(&self) -> usize {
        self.engine.session().active.index()
    }

    fn tab(&self, side: usize) -> &filecraft_engine::Tab {
        let p = &self.engine.session().panels[side];
        &p.tabs[p.active_tab]
    }

    fn cursor_entry(&self) -> Option<Entry> {
        let tab = self.tab(self.active());
        let c = tab.cursor.as_ref()?;
        tab.entries.iter().find(|e| &e.name == c).cloned()
    }

    fn named(&self, name: &RawPath, extra: Value) -> Value {
        let mut m = match extra {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        put_raw_field(&mut m, "name", name);
        m.insert("target".into(), target(self.active()));
        Value::Object(m)
    }

    // --- actions (each is one engine command, keyboard and mouse share them) ---------------

    fn move_cursor(&mut self, by: i64) {
        let t = target(self.active());
        self.run("cursor.move", json!({"target": t, "by": by}));
        self.scroll_to_cursor = true;
    }

    fn cursor_to(&mut self, to: &str) {
        let t = target(self.active());
        self.run("cursor.move", json!({"target": t, "to": to}));
        self.scroll_to_cursor = true;
    }

    fn toggle_selection_at_cursor(&mut self, advance: bool) {
        if let Some(e) = self.cursor_entry() {
            let p = self.named(&e.name, json!({}));
            self.run("selection.toggle", p);
        }
        if advance {
            self.move_cursor(1);
        }
    }

    fn set_cursor(&mut self, side: usize, name: &RawPath) {
        let mut m = Map::new();
        put_raw_field(&mut m, "name", name);
        m.insert("target".into(), target(side));
        self.run("cursor.set", Value::Object(m));
    }

    fn focus(&mut self, side: usize) {
        if side != self.active() {
            self.run("panel.focus", json!({"panel": side_name(side)}));
        }
    }

    fn enter(&mut self) {
        let t = target(self.active());
        match self.cursor_entry() {
            Some(e) if matches!(e.kind, EntryKind::Dir | EntryKind::Symlink) => {
                self.run("nav.enter", json!({"target": t}));
                self.scroll_to_cursor = true;
            }
            Some(_) => self.open_viewer(),
            None => {}
        }
    }

    fn sort_by(&mut self, key: &str) {
        let side = self.active();
        let cur = self.tab(side).sort;
        let descending = cur.key.as_str() == key && !cur.descending;
        self.run("view.sort_set", json!({"target": target(side), "key": key, "descending": descending}));
    }

    fn other_location(&self) -> Option<Location> {
        self.tab(1 - self.active()).location.clone()
    }

    fn selection_label(&self) -> Option<String> {
        let tab = self.tab(self.active());
        match tab.selection.len() {
            0 => tab.cursor.as_ref().filter(|c| c.as_bytes() != b"..").map(|c| format!("\"{}\"", c.display_lossy())),
            1 => tab.selection.iter().next().map(|c| format!("\"{}\"", c.display_lossy())),
            n => Some(format!("{n} items")),
        }
    }

    pub fn start_transfer(&mut self, moving: bool) {
        if self.selection_label().is_none() {
            return;
        }
        let dest = self.other_location().map(|l| l.display()).unwrap_or_default();
        self.dialog = Some(Dialog::Transfer { moving, dest, background: false });
    }

    fn start_remove(&mut self, permanent: bool) {
        if let Some(what) = self.selection_label() {
            self.dialog = Some(Dialog::Remove { permanent, what });
        }
    }

    fn start_rename(&mut self) {
        if let Some(e) = self.cursor_entry() {
            self.dialog = Some(Dialog::Rename { name: e.name.display_lossy(), from: e.name });
        }
    }

    /// Confirms the open dialog (Enter or the OK button).
    pub fn confirm_dialog(&mut self) {
        let Some(d) = self.dialog.take() else { return };
        let t = target(self.active());
        let r = match d {
            Dialog::Transfer { moving, dest, background } => {
                let dest = Location::Local(filecraft_platform::path_to_raw(Path::new(&dest)));
                let mode = if background { "background" } else { "foreground" };
                self.cmd_raw(if moving { "file.move" } else { "file.copy" }, json!({"target": t, "dest": dest.to_json(), "mode": mode}))
            }
            Dialog::Mkdir { name } if !name.is_empty() => self.cmd_raw("file.mkdir", json!({"target": t, "name": name})),
            Dialog::Mkdir { .. } => Ok(json!({})),
            Dialog::Rename { from, name } => {
                let mut m = Map::new();
                put_raw_field(&mut m, "name", &from);
                m.insert("target".into(), t);
                m.insert("new_name".into(), json!(name));
                // `file.rename` takes `source`; give it as a location inside the current dir.
                let here = self.tab(self.active()).location.clone();
                match here {
                    Some(Location::Local(dir)) => {
                        let mut p = dir.into_bytes();
                        if p.last() != Some(&b'/') {
                            p.push(b'/');
                        }
                        p.extend_from_slice(from.as_bytes());
                        m.insert("source".into(), Location::Local(RawPath::from_bytes(p)).to_json());
                        self.cmd_raw("file.rename", Value::Object(m))
                    }
                    _ => Ok(json!({})),
                }
            }
            Dialog::Remove { permanent, .. } => {
                if permanent {
                    self.cmd_raw("file.delete", json!({"target": t, "confirm": true}))
                } else {
                    self.cmd_raw("file.trash", json!({"target": t}))
                }
            }
        };
        self.report(r);
        // Clear the selection after an accepted batch, like TC does.
        let t = target(self.active());
        let _ = self.cmd_raw("selection.clear", json!({"target": t}));
    }

    pub fn open_viewer(&mut self) {
        let Some(e) = self.cursor_entry() else { return };
        if e.kind != EntryKind::File {
            return;
        }
        let Some(Location::Local(dir)) = self.tab(self.active()).location.clone() else { return };
        let path: PathBuf = filecraft_platform::raw_to_path(&dir).join(filecraft_platform::raw_to_path(&e.name));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Read;
            let r = std::fs::File::open(&path).and_then(|f| {
                let mut buf = Vec::new();
                f.take(VIEWER_LIMIT + 1).read_to_end(&mut buf)?;
                let truncated = buf.len() as u64 > VIEWER_LIMIT;
                buf.truncate(usize::try_from(VIEWER_LIMIT).unwrap_or(usize::MAX));
                Ok((buf, truncated))
            });
            let _ = tx.send(r.map_err(|e| e.to_string()));
        });
        self.viewer = Some(Viewer { title: e.name.display_lossy(), lines: Vec::new(), truncated: false, error: None, rx: Some(rx) });
    }

    /// Waits (bounded) for the viewer's loader; for tests and the host's first frame.
    pub fn wait_viewer(&mut self, timeout: std::time::Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while self.viewer.as_ref().is_some_and(|v| v.rx.is_some()) && std::time::Instant::now() < deadline {
            self.poll_viewer();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn poll_viewer(&mut self) -> bool {
        let Some(v) = self.viewer.as_mut() else { return false };
        let Some(rx) = &v.rx else { return false };
        match rx.try_recv() {
            Ok(Ok((bytes, truncated))) => {
                v.lines = String::from_utf8_lossy(&bytes).lines().map(|l| l.replace('\t', "    ")).collect();
                v.truncated = truncated;
                v.rx = None;
                true
            }
            Ok(Err(e)) => {
                v.error = Some(e);
                v.rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                v.rx = None;
                true
            }
        }
    }

    // --- keyboard ------------------------------------------------------------------------

    fn key(ctx: &egui::Context, m: Modifiers, k: Key) -> bool {
        ctx.input_mut(|i| i.consume_key(m, k))
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.viewer.is_some() {
            if Self::key(ctx, Modifiers::NONE, Key::Escape) || Self::key(ctx, Modifiers::NONE, Key::F3) || Self::key(ctx, Modifiers::NONE, Key::F10) {
                self.viewer = None;
            }
            return;
        }
        if self.dialog.is_some() {
            if Self::key(ctx, Modifiers::NONE, Key::Escape) {
                self.dialog = None;
            } else if Self::key(ctx, Modifiers::NONE, Key::Enter) {
                self.confirm_dialog();
            }
            return;
        }
        if let Some(op) = self.pending_decision() {
            // The collision dialog owns the keyboard: 1-9 pick an option, A toggles "apply to all".
            let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            if Self::key(ctx, Modifiers::NONE, Key::A) {
                self.apply_to_rest = !self.apply_to_rest;
            }
            if let Some(i) = digits.iter().position(|k| Self::key(ctx, Modifiers::NONE, *k))
                && let Some(option) = op["decision"]["options"].get(i).and_then(|o| o["id"].as_str())
            {
                let option = option.to_owned();
                self.resolve(&op, &option);
            }
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            return;
        }
        const N: Modifiers = Modifiers::NONE;
        const C: Modifiers = Modifiers::COMMAND;
        const S: Modifiers = Modifiers::SHIFT;
        const A: Modifiers = Modifiers::ALT;
        if let Some(q) = self.quick.as_mut() {
            if Self::key(ctx, N, Key::Escape) || Self::key(ctx, N, Key::Enter) {
                self.quick = None;
                return;
            }
            if Self::key(ctx, N, Key::Backspace) {
                q.pop();
                let q = q.clone();
                self.quick_jump(&q);
                return;
            }
        }
        // Printable text starts or extends quick search (TC "letters only").
        let typed: String = ctx.input_mut(|i| {
            let mut s = String::new();
            if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command {
                return s;
            }
            i.events.retain(|e| match e {
                egui::Event::Text(t) if self.quick.is_some() || !t.starts_with([' ', '+', '-', '*']) => {
                    s.push_str(t);
                    false
                }
                _ => true,
            });
            s
        });
        if !typed.is_empty() {
            let q = self.quick.get_or_insert_with(String::new);
            q.push_str(&typed);
            let q = q.clone();
            self.quick_jump(&q);
            return;
        }
        let side = self.active();
        let t = target(side);
        let page = 20;
        if Self::key(ctx, N, Key::ArrowUp) {
            self.move_cursor(-1);
        } else if Self::key(ctx, N, Key::ArrowDown) {
            self.move_cursor(1);
        } else if Self::key(ctx, N, Key::PageUp) {
            self.move_cursor(-page);
        } else if Self::key(ctx, N, Key::PageDown) {
            self.move_cursor(page);
        } else if Self::key(ctx, N, Key::Home) {
            self.cursor_to("first");
        } else if Self::key(ctx, N, Key::End) {
            self.cursor_to("last");
        } else if Self::key(ctx, N, Key::Enter) {
            self.enter();
        } else if Self::key(ctx, N, Key::Backspace) {
            self.run("nav.parent", json!({"target": t}));
            self.scroll_to_cursor = true;
        } else if Self::key(ctx, A, Key::ArrowLeft) {
            self.run("nav.back", json!({"target": t}));
        } else if Self::key(ctx, A, Key::ArrowRight) {
            self.run("nav.forward", json!({"target": t}));
        } else if Self::key(ctx, N, Key::Tab) {
            self.focus(1 - side);
        } else if Self::key(ctx, N, Key::Insert) {
            self.toggle_selection_at_cursor(true);
        } else if Self::key(ctx, N, Key::Space) {
            self.toggle_selection_at_cursor(false);
        } else if Self::key(ctx, C, Key::A) || Self::key(ctx, N, Key::Plus) {
            self.run("selection.all", json!({"target": t}));
        } else if Self::key(ctx, N, Key::Minus) {
            self.run("selection.clear", json!({"target": t}));
        } else if Self::key(ctx, N, Key::NumpadMultiply) {
            self.run("selection.invert", json!({"target": t}));
        } else if Self::key(ctx, C, Key::T) {
            let loc = self.tab(side).location.as_ref().map(Location::to_json);
            let mut p = json!({"target": t});
            if let Some(l) = loc {
                p["location"] = l;
            }
            self.run("tab.open", p);
        } else if Self::key(ctx, C, Key::W) {
            if self.engine.session().panels[side].tabs.len() > 1 {
                let index = self.engine.session().panels[side].active_tab;
                self.run("tab.close", json!({"target": t, "index": index}));
            }
        } else if Self::key(ctx, C | S, Key::Tab) || Self::key(ctx, C, Key::Tab) {
            // Shift is checked first: consume_key matches modifiers exactly.
            let shift = ctx.input(|i| i.modifiers.shift);
            let p = &self.engine.session().panels[side];
            let n = p.tabs.len();
            let next = if shift { (p.active_tab + n - 1) % n } else { (p.active_tab + 1) % n };
            self.run("tab.activate", json!({"target": t, "index": next}));
        } else if Self::key(ctx, C, Key::U) {
            self.run("panel.swap", json!({}));
            self.view_mode.swap(0, 1);
        } else if Self::key(ctx, C, Key::R) {
            self.run("nav.refresh", json!({"target": t}));
        } else if Self::key(ctx, C, Key::H) {
            let show = !self.tab(side).show_hidden;
            self.run("view.hidden_set", json!({"target": t, "show": show}));
        } else if Self::key(ctx, C, Key::F1) {
            self.view_mode[side] = ViewMode::Brief;
        } else if Self::key(ctx, C, Key::F2) {
            self.view_mode[side] = ViewMode::Full;
        } else if Self::key(ctx, C, Key::F3) {
            self.sort_by("name");
        } else if Self::key(ctx, C, Key::F4) {
            self.sort_by("extension");
        } else if Self::key(ctx, C, Key::F5) {
            self.sort_by("modified");
        } else if Self::key(ctx, C, Key::F6) {
            self.sort_by("size");
        } else if Self::key(ctx, N, Key::F3) {
            self.open_viewer();
        } else if Self::key(ctx, N, Key::F5) {
            self.start_transfer(false);
        } else if Self::key(ctx, S, Key::F6) {
            self.start_rename();
        } else if Self::key(ctx, N, Key::F6) {
            self.start_transfer(true);
        } else if Self::key(ctx, N, Key::F7) {
            self.dialog = Some(Dialog::Mkdir { name: String::new() });
        } else if Self::key(ctx, S, Key::F8) || Self::key(ctx, S, Key::Delete) {
            self.start_remove(true);
        } else if Self::key(ctx, N, Key::F8) || Self::key(ctx, N, Key::Delete) {
            self.start_remove(false);
        } else if Self::key(ctx, N, Key::F10) || Self::key(ctx, A, Key::F4) {
            self.quit_requested = true;
        }
    }

    /// Moves the cursor to the first visible entry starting with `q` (case-insensitive).
    fn quick_jump(&mut self, q: &str) {
        let side = self.active();
        let needle = q.to_lowercase();
        let hit = self.tab(side).view().into_iter().find(|e| e.name.display_lossy().to_lowercase().starts_with(&needle)).map(|e| e.name);
        if let Some(name) = hit {
            self.set_cursor(side, &name);
            self.scroll_to_cursor = true;
        }
    }

    // --- drawing -------------------------------------------------------------------------

    /// One frame. The host calls it from `egui::Context::run_ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.handle_keys(&ctx);
        egui::Panel::bottom("fc-keys").show(ui, |ui| self.key_bar(ui));
        egui::Panel::bottom("fc-status").show(ui, |ui| self.status_line(ui));
        if !self.operations.is_empty() {
            egui::Panel::bottom("fc-ops").show(ui, |ui| self.operations_strip(ui));
        }
        let width = ui.available_width();
        ui.horizontal_top(|ui| {
            for side in 0..2 {
                ui.allocate_ui_with_layout(egui::vec2(width / 2.0 - 4.0, ui.available_height()), egui::Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width / 2.0 - 4.0);
                    ui.set_min_height(ui.available_height());
                    ui.push_id(side, |ui| self.panel(ui, side));
                });
            }
        });
        self.scroll_to_cursor = false;
        self.dialogs(&ctx);
        self.collision_dialog(&ctx);
        self.viewer_window(&ctx);
    }

    fn key_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let keys: [(&str, &str); 7] =
                [("F3", "View"), ("F5", "Copy"), ("F6", "Move"), ("F7", "MkDir"), ("F8", "Trash"), ("Shift+F8", "Delete"), ("F10", "Quit")];
            for (k, label) in keys {
                if ui.button(format!("{k} {label}")).clicked() {
                    match k {
                        "F3" => self.open_viewer(),
                        "F5" => self.start_transfer(false),
                        "F6" => self.start_transfer(true),
                        "F7" => self.dialog = Some(Dialog::Mkdir { name: String::new() }),
                        "F8" => self.start_remove(false),
                        "Shift+F8" => self.start_remove(true),
                        _ => self.quit_requested = true,
                    }
                }
            }
        });
    }

    fn status_line(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let tab = self.tab(self.active());
            let total = tab.view().len();
            let sel = tab.selection.len();
            let bytes: u64 = tab.entries.iter().filter(|e| tab.selection.contains(&e.name)).filter_map(|e| e.size.known()).sum();
            ui.label(format!("{sel} / {total} selected, {} B", format_size(bytes)));
            if let Some(q) = &self.quick {
                ui.separator();
                ui.label(RichText::new(format!("Search: {q}_")).strong());
            }
            if let Some(s) = &self.status {
                ui.separator();
                ui.label(RichText::new(s).color(ui.visuals().warn_fg_color));
            }
        });
    }

    fn panel(&mut self, ui: &mut Ui, side: usize) {
        let active = self.active() == side;
        let session = self.engine.session();
        let panel = &session.panels[side];
        // Tabs.
        let mut clicked_tab = None;
        if panel.tabs.len() > 1 {
            ui.horizontal(|ui| {
                for (i, tab) in panel.tabs.iter().enumerate() {
                    let name = tab.location.as_ref().map(|l| {
                        let d = l.display();
                        d.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/").to_owned()
                    });
                    if ui.selectable_label(i == panel.active_tab, name.unwrap_or_else(|| "…".into())).clicked() {
                        clicked_tab = Some(i);
                    }
                }
            });
        }
        let tab = &panel.tabs[panel.active_tab];
        let path = tab.location.as_ref().map(Location::display).unwrap_or_default();
        let loading = tab.pending.is_some();
        let header = RichText::new(format!("{path}{}", if loading { "  (reading…)" } else { "" })).monospace();
        let header = if active { header.strong().color(ui.visuals().selection.stroke.color) } else { header };
        let header_resp = ui.add(egui::Label::new(header).truncate().sense(Sense::click()));
        let view = tab.view();
        let cursor = tab.cursor.clone();
        let selection = tab.selection.clone();
        let sort = tab.sort;
        let mode = self.view_mode[side];
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
        let mut clicked: Option<(RawPath, bool, bool)> = None; // name, double, toggle
        let mut sort_click: Option<&str> = None;
        let scroll = self.scroll_to_cursor && active;
        if mode == ViewMode::Full {
            let w = ui.available_width();
            let cols = [w - 300.0_f32.min(w * 0.6), 60.0, 100.0, 140.0];
            // Header painted at the same x positions as the rows; a click sorts by that column.
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), Sense::click());
            let font = egui::TextStyle::Body.resolve(ui.style());
            let mut x = rect.left();
            for (i, (label, key)) in [("Name", "name"), ("Ext", "extension"), ("Size", "size"), ("Date (UTC)", "modified")].into_iter().enumerate() {
                let mark = if sort.key.as_str() == key { if sort.descending { " v" } else { " ^" } } else { "" };
                let (anchor, pos) = if i == 2 {
                    (egui::Align2::RIGHT_CENTER, x + cols[2] - 6.0)
                } else {
                    (egui::Align2::LEFT_CENTER, x + if i == 3 { 4.0 } else { 2.0 })
                };
                ui.painter().text(egui::pos2(pos, rect.center().y), anchor, format!("{label}{mark}"), font.clone(), ui.visuals().strong_text_color());
                if resp.clicked() && resp.interact_pointer_pos().is_some_and(|p| p.x >= x && p.x < x + cols[i]) {
                    sort_click = Some(key);
                }
                x += cols[i];
            }
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, view.len(), |ui, range| {
                for e in &view[range] {
                    let name = e.name.display_lossy();
                    let (stem, ext) = split_ext(&name, e.kind);
                    let is_cursor = cursor.as_ref() == Some(&e.name);
                    let is_sel = selection.contains(&e.name);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                    if is_cursor {
                        let fill = if active { ui.visuals().selection.bg_fill } else { ui.visuals().faint_bg_color };
                        ui.painter().rect_filled(rect, 2.0, fill);
                        if scroll {
                            ui.scroll_to_rect(rect, None);
                        }
                    }
                    let color = if is_sel {
                        Color32::from_rgb(230, 70, 70)
                    } else if is_cursor && active {
                        ui.visuals().strong_text_color()
                    } else {
                        ui.visuals().text_color()
                    };
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let p = ui.painter_at(rect);
                    let y = rect.center().y;
                    let shown = if e.kind == EntryKind::Dir { format!("[{stem}]") } else { stem.to_owned() };
                    p.text(egui::pos2(rect.left() + 2.0, y), egui::Align2::LEFT_CENTER, shown, font.clone(), color);
                    let mut x = rect.left() + cols[0];
                    p.text(egui::pos2(x, y), egui::Align2::LEFT_CENTER, ext, font.clone(), color);
                    x += cols[1] + cols[2];
                    let size = match e.kind {
                        EntryKind::Dir => "<DIR>".to_owned(),
                        _ => e.size.known().map(format_size).unwrap_or_default(),
                    };
                    p.text(egui::pos2(x - 6.0, y), egui::Align2::RIGHT_CENTER, size, font.clone(), color);
                    let date = e.modified_ns.known().map(format_time).unwrap_or_default();
                    p.text(egui::pos2(x + 4.0, y), egui::Align2::LEFT_CENTER, date, font, color);
                    if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                        let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                        clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                    }
                }
            });
        } else {
            // Brief: names in columns, column-major, like TC.
            let col_w = 180.0;
            let rows = ((ui.available_height() / row_h).floor() as usize).max(1);
            let cols = view.len().div_ceil(rows);
            egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for c in 0..cols {
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            for e in view.iter().skip(c * rows).take(rows) {
                                let is_cursor = cursor.as_ref() == Some(&e.name);
                                let name = e.name.display_lossy();
                                let shown = if e.kind == EntryKind::Dir { format!("[{name}]") } else { name };
                                let mut text = RichText::new(shown);
                                if selection.contains(&e.name) {
                                    text = text.color(Color32::from_rgb(230, 70, 70));
                                }
                                let resp = ui.add_sized([col_w, row_h], egui::Button::selectable(is_cursor && active, text).frame(is_cursor));
                                if is_cursor && scroll {
                                    resp.scroll_to_me(Some(Align::Center));
                                }
                                if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                                    let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                                    clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                                }
                            }
                        });
                    }
                });
            });
        }
        // Apply clicks after drawing (the session is borrowed while drawing).
        if header_resp.clicked() || clicked.is_some() || sort_click.is_some() || clicked_tab.is_some() {
            self.focus(side);
        }
        if let Some(i) = clicked_tab {
            self.run("tab.activate", json!({"target": target(side), "index": i}));
        }
        if let Some(key) = sort_click {
            self.sort_by(key);
        }
        if let Some((name, double, toggle)) = clicked {
            self.set_cursor(side, &name);
            if toggle {
                self.toggle_selection_at_cursor(false);
            } else if double {
                self.enter();
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        let mut ok = false;
        let mut cancel = false;
        let what = {
            let tab = {
                let p = &self.engine.session().panels[self.engine.session().active.index()];
                &p.tabs[p.active_tab]
            };
            match tab.selection.len() {
                0 => tab.cursor.as_ref().map(|c| format!("\"{}\"", c.display_lossy())).unwrap_or_default(),
                n => format!("{n} items"),
            }
        };
        egui::Modal::new(egui::Id::unique("fc-dialog")).show(ctx, |ui| {
            ui.set_min_width(420.0);
            match dialog {
                Dialog::Transfer { moving, dest, background } => {
                    ui.heading(if *moving { "Move" } else { "Copy" });
                    ui.label(format!("{what} to:"));
                    ui.add(egui::TextEdit::singleline(dest).desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(background, "Run in background");
                }
                Dialog::Mkdir { name } => {
                    ui.heading("New directory");
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                }
                Dialog::Rename { name, .. } => {
                    ui.heading("Rename");
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                }
                Dialog::Remove { permanent, what } => {
                    ui.heading(if *permanent { "Delete permanently" } else { "Move to trash" });
                    ui.label(if *permanent { format!("Delete {what}? This cannot be undone.") } else { format!("Move {what} to the trash?") });
                }
            }
            ui.horizontal(|ui| {
                ok = ui.button("OK (Enter)").clicked();
                cancel = ui.button("Cancel (Esc)").clicked();
            });
        });
        if ok {
            self.confirm_dialog();
        } else if cancel {
            self.dialog = None;
        }
    }

    fn operations_strip(&mut self, ui: &mut Ui) {
        let mut action: Option<(&str, Value)> = None;
        for op in &self.operations {
            let id = op["id"].as_u64().unwrap_or(0);
            let state = op["state"].as_str().unwrap_or("");
            let pr = &op["progress"];
            let done = pr["done_bytes"].as_u64().unwrap_or(0);
            let total = pr["total_bytes"].as_u64().unwrap_or(0);
            let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            ui.horizontal(|ui| {
                ui.label(format!("#{id} {} [{state}]", op["kind"].as_str().unwrap_or("")));
                ui.add(egui::ProgressBar::new(frac).desired_width(240.0).show_percentage());
                ui.label(format!("{} / {} B", format_size(done), format_size(total)));
                let running = matches!(state, "running" | "paused" | "queued" | "waiting_for_user" | "planning");
                if running {
                    let paused = op["paused"].as_bool().unwrap_or(false);
                    if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
                        action = Some((if paused { "operation.resume" } else { "operation.pause" }, json!({"id": id})));
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some(("operation.cancel", json!({"id": id})));
                    }
                    let bg = op["mode"] == "background";
                    if ui.button(if bg { "Foreground" } else { "Background" }).clicked() {
                        action = Some(("operation.set_mode", json!({"id": id, "mode": if bg { "foreground" } else { "background" }})));
                    }
                } else if let Some(f) = op["report"]["failures"].as_array().filter(|f| !f.is_empty()) {
                    ui.label(
                        RichText::new(format!("{} failed: {}", f.len(), f[0]["error"]["message"].as_str().unwrap_or("")))
                            .color(ui.visuals().warn_fg_color),
                    );
                }
            });
        }
        if let Some((c, p)) = action {
            self.run(c, p);
        }
    }

    fn collision_dialog(&mut self, ctx: &egui::Context) {
        let Some(op) = self.pending_decision() else { return };
        let d = &op["decision"];
        let mut answer: Option<String> = None;
        let mut apply = self.apply_to_rest;
        egui::Modal::new(egui::Id::unique("fc-collision")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading("Target exists");
            ui.label(d["message"].as_str().unwrap_or(""));
            ui.horizontal_wrapped(|ui| {
                for o in d["options"].as_array().into_iter().flatten() {
                    let n = d["options"].as_array().and_then(|a| a.iter().position(|x| x == o)).unwrap_or(0) + 1;
                    if ui.button(format!("{n} {}", o["label"].as_str().unwrap_or("?"))).clicked() {
                        answer = o["id"].as_str().map(str::to_owned);
                    }
                }
            });
            if d["apply_to_rest"].as_bool().unwrap_or(false) {
                ui.checkbox(&mut apply, "Apply to all remaining (A)");
            }
        });
        self.apply_to_rest = apply;
        if let Some(option) = answer {
            self.resolve(&op, &option);
        }
    }

    /// The first operation waiting for an answer that has not been given yet.
    pub fn pending_decision(&self) -> Option<Value> {
        self.operations
            .iter()
            .find(|o| {
                let d = &o["decision"];
                !d.is_null() && self.answered != Some((o["id"].as_u64().unwrap_or(0), d["id"].as_u64().unwrap_or(0)))
            })
            .cloned()
    }

    fn resolve(&mut self, op: &Value, option: &str) {
        let d = &op["decision"];
        self.answered = Some((op["id"].as_u64().unwrap_or(0), d["id"].as_u64().unwrap_or(0)));
        let apply = self.apply_to_rest && d["apply_to_rest"].as_bool().unwrap_or(false);
        self.run("operation.resolve_collision", json!({"id": op["id"], "request_id": d["id"], "option": option, "apply_to_rest": apply}));
        self.apply_to_rest = false;
    }

    fn viewer_window(&mut self, ctx: &egui::Context) {
        let Some(v) = self.viewer.as_ref() else { return };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-viewer")).show(ctx, |ui| {
            let size = ctx.content_rect().size() * 0.92;
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.horizontal(|ui| {
                ui.heading(&v.title);
                if v.truncated {
                    ui.label(format!("(first {} MiB)", VIEWER_LIMIT >> 20));
                }
                if ui.button("Close (Esc)").clicked() {
                    close = true;
                }
            });
            if let Some(e) = &v.error {
                ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
            } else if v.rx.is_some() {
                ui.spinner();
            } else {
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, row_h, v.lines.len(), |ui, range| {
                    for line in &v.lines[range] {
                        ui.label(RichText::new(line).monospace());
                    }
                });
            }
        });
        if close {
            self.viewer = None;
        }
    }
}
