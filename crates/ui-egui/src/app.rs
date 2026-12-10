//! The FileCraft egui frontend (FC.04, M1). Presentation state only (FC-ARC-10): everything
//! that changes files or panels goes through engine commands, exactly as CLI/MCP would send them.

use std::path::Path;
use std::sync::mpsc;

use egui::{Align, Key, Modifiers, RichText, Sense, Ui};
use filecraft_engine::{Engine, is_parent_row};
use filecraft_model::{CommandEnvelope, Entry, EntryKind, FcError, Location, RawPath, ResponseEnvelope, put_raw_field};
use filecraft_platform::TimeZone;
use serde_json::{Map, Value, json};

use crate::icons;
use crate::theme::{self, ModePref, Palette, ThemeInfo};

/// The key reference shown by Help → Keyboard.
pub const KEYS: &[(&str, &str)] = &[
    ("Arrows, PgUp/PgDn, Home/End", "move the cursor"),
    ("Enter / Backspace", "open / go up"),
    ("Alt+Left / Alt+Right", "back / forward"),
    ("Tab", "other panel"),
    ("Insert, Space, right click", "select"),
    ("+  -  Num *", "select all / none / invert"),
    ("letters", "quick search (Esc ends)"),
    ("Ctrl+T / Ctrl+W / Ctrl+Tab", "new / close / next tab"),
    ("Ctrl+U", "swap panels"),
    ("Ctrl+R / Ctrl+H", "refresh / hidden files"),
    ("Ctrl+F1 / Ctrl+F2", "Brief / Full"),
    ("Ctrl+F3 … Ctrl+F6", "sort by name, extension, date, size"),
    ("F3", "view"),
    ("F5 / F6 / Shift+F6", "copy / move / rename"),
    ("F7", "new directory"),
    ("F8 / Shift+F8", "trash / delete permanently"),
    ("Alt+F5 / Alt+F9", "pack / unpack"),
    ("Ctrl+M", "Multi-Rename"),
    ("Ctrl+D", "directory hotlist"),
    ("1-9, A", "collision dialog: option, apply to all"),
    ("F10", "quit"),
];

/// Largest file the M1 viewer loads (the streaming viewer comes in FC.07).
pub const VIEWER_LIMIT: u64 = 16 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Brief,
    Full,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    Transfer {
        moving: bool,
        dest: String,
        background: bool,
    },
    Mkdir {
        name: String,
    },
    Rename {
        from: RawPath,
        name: String,
    },
    Remove {
        permanent: bool,
        what: String,
    },
    /// Alt+F5: archive name and format (ZIP or TAR.GZ) in the other panel.
    Pack {
        name: String,
        zip: bool,
    },
    /// Alt+F9: target directory, optionally a subdirectory named after the archive.
    Unpack {
        dest: String,
        subdir: bool,
    },
    /// Confirms switching on writing into ZIP archives (D-27).
    ZipWrite,
    /// Ctrl+D: saved directories (FC-SET-01); 1-9 open, the field adds the current one.
    Hotlist,
    /// Ctrl+I or the RESTRICTED SESSION indicator: the session's access policy, read-only (FC-AP-06).
    AccessPolicy,
}

/// Viewer loader result: the bytes and whether the file was longer than [`VIEWER_LIMIT`].
type LoadResult = Result<(Vec<u8>, bool), String>;

/// Ctrl+M Multi-Rename (D-30): Total Commander's tool. Every field change previews again; only
/// Start changes files.
#[derive(Clone, Debug)]
pub struct MultiRename {
    pub name_mask: String,
    pub ext_mask: String,
    pub search: String,
    pub replace: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub case: &'static str,
    pub counter_start: i64,
    pub counter_step: i64,
    pub counter_digits: u64,
    /// The names being renamed, in panel order (fixed when the tool opens).
    names: Vec<RawPath>,
    /// The names before the last Start, for Undo.
    before: Option<Vec<RawPath>>,
    pub rows: Vec<Value>,
    token: Option<String>,
    previewed: Option<Value>,
    pub status: String,
    pub results: Vec<String>,
    show_results: bool,
}

const CASES: [(&str, &str); 5] = [
    ("unchanged", "Unchanged"),
    ("lower", "lowercase"),
    ("upper", "UPPERCASE"),
    ("first_upper", "First letter uppercase"),
    ("words_upper", "First Of Each Word"),
];

impl MultiRename {
    fn spec(&self) -> Value {
        json!({
            "name_mask": self.name_mask, "ext_mask": self.ext_mask, "search": self.search, "replace": self.replace,
            "regex": self.regex, "case_sensitive": self.case_sensitive, "case": self.case,
            "counter_start": self.counter_start, "counter_step": self.counter_step, "counter_digits": self.counter_digits,
        })
    }
}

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
    /// Theme by id, mode, and the palette resolved from them (D-24).
    theme_id: String,
    mode: ModePref,
    palette: Palette,
    themes: Vec<ThemeInfo>,
    applied: Option<(String, bool)>,
    fonts_installed: bool,
    /// Text of a path box while it is being edited.
    path_edit: [Option<String>; 2],
    show_keys: bool,
    /// The open Multi-Rename tool.
    pub multi_rename: Option<MultiRename>,
    /// Zone of the dates in the panels (`TZ`, else `/etc/localtime`), read once at start.
    time_zone: TimeZone,
    /// The access policy detail, built once when opened (large grant lists are not rebuilt per frame).
    access_rows: Option<AccessRows>,
}

/// Rows of the access policy detail: one engine snapshot, formatted once (FC-AP-06).
pub struct AccessRows {
    pub root: String,
    pub restrictive: bool,
    pub read_mode: String,
    pub write_mode: String,
    /// (kind, virtual path, note): `READ`/`WRITE`, the path as given (`./src`), `pending` or "".
    pub rows: Vec<(&'static str, String, &'static str)>,
}

impl AccessRows {
    fn from_snapshot(v: &Value) -> AccessRows {
        let mode = |m: &Value| match m["mode"].as_str() {
            Some("all_within_root") => "ALL WITHIN ROOT".to_owned(),
            Some("none") => "NONE".to_owned(),
            _ => format!("{} path(s)", m["paths"].as_array().map_or(0, Vec::len)),
        };
        let mut rows = Vec::new();
        for (kind, key) in [("READ", "read"), ("WRITE", "write")] {
            for g in v[key]["paths"].as_array().into_iter().flatten() {
                let path = g["path"].as_str().unwrap_or("?");
                rows.push((kind, format!(".{path}"), if g["pending"] == true { "pending" } else { "" }));
            }
        }
        AccessRows {
            root: v["root"].as_str().unwrap_or("?").to_owned(),
            restrictive: v["restrictive_root"] == true,
            read_mode: mode(&v["read"]),
            write_mode: mode(&v["write"]),
            rows,
        }
    }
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

/// `YYYY-MM-DD HH:MM` in UTC.
pub fn format_time(ns: i128) -> String {
    format_time_in(ns, &TimeZone::utc())
}

/// `YYYY-MM-DD HH:MM` in zone `tz` (the panels use the local zone).
pub fn format_time_in(ns: i128, tz: &TimeZone) -> String {
    let secs = i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0);
    let (y, m, d, hh, mm, _) = tz.local(secs);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

/// The `..` row gets an "up" arrow, everything else its file-type icon.
fn paint_row_icon(painter: &egui::Painter, name: &str, kind: EntryKind, up: bool, rect: egui::Rect, p: &Palette) {
    if up {
        icons::paint(painter, "arrow-up", rect.shrink(2.0), p.muted);
    } else {
        icons::paint_file(painter, icons::file_kind(name, kind == EntryKind::Dir), rect, p.dark, p.faint);
    }
}

fn is_archive(name: &RawPath) -> bool {
    filecraft_engine::archive_format(name.as_bytes())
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
            theme_id: "filecraft".into(),
            mode: ModePref::System,
            palette: theme::base_palette(true),
            themes: theme::themes(),
            applied: None,
            fonts_installed: false,
            path_edit: [None, None],
            show_keys: false,
            multi_rename: None,
            time_zone: filecraft_platform::local_time_zone(),
            access_rows: None,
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
        if is_parent_row(c) {
            return tab.rows(self.engine.parent_row()).into_iter().next().filter(|e| is_parent_row(&e.name));
        }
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
            Some(e) if matches!(e.kind, EntryKind::Dir | EntryKind::Symlink) || (e.kind == EntryKind::File && is_archive(&e.name)) => {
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
            0 => tab.cursor.as_ref().filter(|c| !is_parent_row(c)).map(|c| format!("\"{}\"", c.display_lossy())),
            1 => tab.selection.iter().next().map(|c| format!("\"{}\"", c.display_lossy())),
            n => Some(format!("{n} items")),
        }
    }

    pub fn start_transfer(&mut self, moving: bool) {
        if self.selection_label().is_none() {
            return;
        }
        let dest = self.other_location().map(|l| self.engine.display_location(&l)).unwrap_or_default();
        self.dialog = Some(Dialog::Transfer { moving, dest, background: false });
    }

    fn start_remove(&mut self, permanent: bool) {
        if let Some(what) = self.selection_label() {
            self.dialog = Some(Dialog::Remove { permanent, what });
        }
    }

    fn start_pack(&mut self) {
        let tab = self.tab(self.active());
        let base = match tab.selection.len() {
            0 => tab.cursor.as_ref().filter(|c| !is_parent_row(c)).map(RawPath::display_lossy),
            1 => tab.selection.iter().next().map(RawPath::display_lossy),
            _ => tab.location.as_ref().map(|l| self.engine.display_location(l).rsplit('/').find(|s| !s.is_empty()).unwrap_or("archive").to_owned()),
        };
        if let Some(base) = base {
            self.dialog = Some(Dialog::Pack { name: format!("{base}.zip"), zip: true });
        }
    }

    fn start_unpack(&mut self) {
        if self.cursor_entry().is_some_and(|e| e.kind == EntryKind::File && is_archive(&e.name)) {
            let dest = self.other_location().map(|l| self.engine.display_location(&l)).unwrap_or_default();
            self.dialog = Some(Dialog::Unpack { dest, subdir: false });
        }
    }

    /// Opens the access policy detail (restricted sessions only); one snapshot of the engine's
    /// policy, never the launcher's argv.
    pub fn open_access_policy(&mut self) {
        if let Some(p) = self.engine.access_policy() {
            self.access_rows = Some(AccessRows::from_snapshot(&p.to_json(false)));
            self.dialog = Some(Dialog::AccessPolicy);
        }
    }

    /// The open access policy detail, if any (for tests and the TUI contract).
    pub fn access_rows(&self) -> Option<&AccessRows> {
        self.access_rows.as_ref().filter(|_| self.dialog == Some(Dialog::AccessPolicy))
    }

    /// Opens Ctrl+M for the selection (or the entry under the cursor).
    pub fn start_multi_rename(&mut self) {
        let tab = self.tab(self.active());
        let names: Vec<RawPath> = if tab.selection.is_empty() {
            tab.cursor.iter().filter(|c| !is_parent_row(c)).cloned().collect()
        } else {
            tab.view().into_iter().filter(|e| tab.selection.contains(&e.name)).map(|e| e.name).collect()
        };
        if names.is_empty() {
            return;
        }
        self.multi_rename = Some(MultiRename {
            name_mask: "[N]".into(),
            ext_mask: "[E]".into(),
            search: String::new(),
            replace: String::new(),
            regex: false,
            case_sensitive: false,
            case: "unchanged",
            counter_start: 1,
            counter_step: 1,
            counter_digits: 1,
            names,
            before: None,
            rows: Vec::new(),
            token: None,
            previewed: None,
            status: "Press Start! to rename.".into(),
            results: Vec::new(),
            show_results: false,
        });
    }

    /// Previews again when a field changed since the last preview.
    fn refresh_rename_preview(&mut self) {
        let Some(m) = self.multi_rename.as_ref() else { return };
        let spec = m.spec();
        if m.previewed.as_ref() == Some(&spec) {
            return;
        }
        let names: Vec<Value> = m.names.iter().map(|n| json!(n.display_lossy())).collect();
        let t = target(self.active());
        let r = self.cmd_raw("rename.preview", json!({"target": t, "names": names, "spec": spec}));
        let Some(m) = self.multi_rename.as_mut() else { return };
        m.previewed = Some(spec);
        match r {
            Ok(v) => {
                m.rows = v["rows"].as_array().cloned().unwrap_or_default();
                m.token = v["token"].as_str().map(str::to_owned);
                let bad = m.rows.iter().filter(|r| !r["error"].is_null()).count();
                m.status = if bad == 0 { "Press Start! to rename.".into() } else { format!("{bad} name(s) cannot be used; they are skipped") };
            }
            Err(e) => {
                m.rows.clear();
                m.token = None;
                m.status = e.message;
            }
        }
    }

    /// Start!: applies the current preview.
    pub fn rename_start(&mut self) {
        self.refresh_rename_preview();
        let Some(token) = self.multi_rename.as_ref().and_then(|m| m.token.clone()) else { return };
        let changes: Vec<String> = self
            .multi_rename
            .as_ref()
            .map(|m| {
                m.rows
                    .iter()
                    .filter(|r| r["changed"] == true)
                    .map(|r| format!("{} → {}", r["old"].as_str().unwrap_or(""), r["new"].as_str().unwrap_or("")))
                    .collect()
            })
            .unwrap_or_default();
        let renamed: Vec<RawPath> = self
            .multi_rename
            .as_ref()
            .map(|m| {
                m.names
                    .iter()
                    .zip(&m.rows)
                    .map(|(n, r)| r["new"].as_str().map_or_else(|| n.clone(), |s| RawPath::from_bytes(s.as_bytes().to_vec())))
                    .collect()
            })
            .unwrap_or_default();
        let r = self.cmd_raw("rename.apply", json!({"token": token}));
        let Some(m) = self.multi_rename.as_mut() else { return };
        match r {
            Ok(_) => {
                m.status = format!("{} renamed.", changes.len());
                m.results = changes;
                m.before = Some(std::mem::replace(&mut m.names, renamed));
                m.previewed = None;
            }
            Err(e) => m.status = e.message,
        }
    }

    /// Undo: renames the last batch back.
    pub fn rename_undo(&mut self) {
        let r = self.cmd_raw("rename.apply", json!({"undo": true}));
        if let Some(m) = self.multi_rename.as_mut() {
            m.status = match r {
                Ok(_) => {
                    if let Some(before) = m.before.take() {
                        m.names = before;
                    }
                    "The last renaming was undone.".into()
                }
                Err(e) => e.message,
            };
            m.previewed = None;
        }
    }

    fn multi_rename_window(&mut self, ctx: &egui::Context) {
        if self.multi_rename.is_none() {
            return;
        }
        // The names on disk change after Start/Undo; the preview follows the panel's listing.
        if self.operations.iter().all(|o| matches!(o["state"].as_str(), Some("completed" | "failed" | "cancelled" | "partial"))) {
            self.refresh_rename_preview();
        }
        let p = self.palette;
        let tab_entries: Vec<Entry> = self.tab(self.active()).entries.clone();
        let location = self.tab(self.active()).location.as_ref().map(Location::display).unwrap_or_default();
        let undo = self.engine.rename_undo_available();
        let Some(m) = self.multi_rename.as_mut() else { return };
        let mut action: Option<&str> = None;
        // Buttons with a visible frame, like the dialog they imitate.
        let tool = |label: &str| egui::Button::new(label).fill(p.sunken).stroke(egui::Stroke::new(1.0, p.border)).min_size(egui::vec2(110.0, 24.0));
        egui::Modal::new(egui::Id::unique("fc-multi-rename")).show(ctx, |ui| {
            let size = ctx.content_rect().size() * egui::vec2(0.94, 0.85);
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.heading("Multi-Rename Tool");
            ui.horizontal_top(|ui| {
                let group = |ui: &mut Ui, title: &str, add: &mut dyn FnMut(&mut Ui)| {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(title).color(p.muted));
                            add(ui);
                        });
                    });
                };
                group(ui, "Rename mask: file name", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut m.name_mask).desired_width(240.0));
                    egui::Grid::new("mr-name").num_columns(2).show(ui, |ui| {
                        for (row, (a, ta, b, tb)) in [
                            ("[N] Name", "[N]", "[YMD] Date", "[YMD]"),
                            ("[N#-#] Range", "[N1-3]", "[hms] Time", "[hms]"),
                            ("[C] Counter", "[C]", "", ""),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let _ = row;
                            if ui.add(tool(a)).clicked() {
                                m.name_mask.push_str(ta);
                            }
                            if !b.is_empty() && ui.add(tool(b)).clicked() {
                                m.name_mask.push_str(tb);
                            }
                            ui.end_row();
                        }
                    });
                });
                group(ui, "Extension", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut m.ext_mask).desired_width(140.0));
                    for (label, token) in [("[E] Ext.", "[E]"), ("[E#-#] Range", "[E1-3]"), ("[C] Counter", "[C]")] {
                        if ui.add(tool(label)).clicked() {
                            m.ext_mask.push_str(token);
                        }
                    }
                });
                group(ui, "Search & Replace", &mut |ui| {
                    egui::Grid::new("mr-sr").num_columns(2).show(ui, |ui| {
                        ui.label("Search for:");
                        ui.add(egui::TextEdit::singleline(&mut m.search).desired_width(200.0));
                        ui.end_row();
                        ui.label("Replace with:");
                        ui.add(egui::TextEdit::singleline(&mut m.replace).desired_width(200.0));
                        ui.end_row();
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut m.case_sensitive, "Aa").on_hover_text("Match upper/lowercase exactly");
                        ui.checkbox(&mut m.regex, "RegEx").on_hover_text("Regular expressions (off: plain text)");
                    });
                    ui.label(RichText::new("Upper/lowercase").color(p.muted));
                    egui::ComboBox::from_id_salt("mr-case").selected_text(CASES.iter().find(|c| c.0 == m.case).map_or("Unchanged", |c| c.1)).show_ui(
                        ui,
                        |ui| {
                            for (id, label) in CASES {
                                ui.selectable_value(&mut m.case, id, label);
                            }
                        },
                    );
                });
                group(ui, "Define counter [C]", &mut |ui| {
                    egui::Grid::new("mr-c").num_columns(2).show(ui, |ui| {
                        ui.label("Start at:");
                        ui.add(egui::DragValue::new(&mut m.counter_start));
                        ui.end_row();
                        ui.label("Step by:");
                        ui.add(egui::DragValue::new(&mut m.counter_step));
                        ui.end_row();
                        ui.label("Digits:");
                        ui.add(egui::DragValue::new(&mut m.counter_digits).range(1..=10));
                        ui.end_row();
                    });
                });
            });
            ui.add_space(6.0);
            let bottom = 44.0;
            let list_h = (ui.available_height() - bottom).max(80.0);
            egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("mr-rows").striped(true).num_columns(6).spacing([16.0, 4.0]).show(ui, |ui| {
                    for h in ["Old name", "Ext.", "New name", "Size", "Date", "Location"] {
                        ui.label(RichText::new(h).font(theme::strong_font(13.0)).color(p.muted));
                    }
                    ui.end_row();
                    for r in &m.rows {
                        let old = r["old"].as_str().unwrap_or("");
                        let e = tab_entries.iter().find(|e| e.name.display_lossy() == old);
                        let (stem, ext) = split_ext(old, e.map_or(EntryKind::File, |e| e.kind));
                        ui.label(stem);
                        ui.label(ext);
                        match r["new"].as_str() {
                            Some(n) => ui.label(n),
                            None => ui.label(RichText::new(r["error"]["message"].as_str().unwrap_or("?")).color(p.warn)),
                        };
                        ui.label(e.and_then(|e| e.size.known()).map(format_size).unwrap_or_default());
                        ui.label(e.and_then(|e| e.modified_ns.known()).map(format_time).unwrap_or_default());
                        ui.label(&location);
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(&m.status);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(tool("Close")).clicked() {
                        action = Some("close");
                    }
                    if ui.add(tool("Result list")).clicked() {
                        m.show_results = !m.show_results;
                    }
                    if ui.add_enabled(undo, tool("Undo")).clicked() {
                        action = Some("undo");
                    }
                    let start = egui::Button::new(RichText::new("Start!").strong().color(p.text))
                        .fill(p.accent_soft)
                        .stroke(egui::Stroke::new(1.0, p.accent_border))
                        .min_size(egui::vec2(110.0, 24.0));
                    if ui.add(start).clicked() {
                        action = Some("start");
                    }
                });
            });
            if m.show_results {
                ui.label(if m.results.is_empty() { "Nothing renamed yet.".to_owned() } else { m.results.join("\n") });
            }
        });
        match action {
            Some("start") => self.rename_start(),
            Some("undo") => self.rename_undo(),
            Some("close") => self.multi_rename = None,
            _ => {}
        }
    }

    pub fn bookmarks(&mut self) -> Vec<Value> {
        self.cmd_raw("bookmark.list", json!({})).ok().and_then(|v| v["bookmarks"].as_array().cloned()).unwrap_or_default()
    }

    fn open_bookmark(&mut self, i: usize) {
        if let Some(id) = self.bookmarks().get(i).and_then(|b| b["id"].as_str().map(str::to_owned)) {
            let t = target(self.active());
            self.run("bookmark.open", json!({"target": t, "id": id}));
            self.dialog = None;
            self.scroll_to_cursor = true;
        }
    }

    /// Adds the active panel's directory, labelled with its last component.
    fn add_bookmark(&mut self) {
        let Some(loc) = self.tab(self.active()).location.clone() else { return };
        let d = self.engine.display_location(&loc);
        let label = d.rsplit(['/', ':']).find(|s| !s.is_empty()).unwrap_or("/").to_owned();
        self.run("bookmark.add", json!({"label": label, "location": loc.to_json()}));
    }

    /// Whether the active panel shows the inside of an archive.
    fn in_archive(&self) -> bool {
        matches!(self.tab(self.active()).location, Some(Location::Archive { .. }))
    }

    fn start_rename(&mut self) {
        if let Some(e) = self.cursor_entry().filter(|e| !is_parent_row(&e.name)) {
            self.dialog = Some(Dialog::Rename { name: e.name.display_lossy(), from: e.name });
        }
    }

    /// Confirms the open dialog (Enter or the OK button).
    pub fn confirm_dialog(&mut self) {
        let Some(d) = self.dialog.take() else { return };
        let t = target(self.active());
        let r = match d {
            Dialog::Transfer { moving, dest, background } => {
                // The other panel may be inside an archive: its display form is not a path.
                let dest = match self.other_location() {
                    Some(l) if self.engine.display_location(&l) == dest => Ok(l),
                    _ => self.engine.user_location(&dest),
                };
                let mode = if background { "background" } else { "foreground" };
                dest.and_then(|dest| {
                    self.cmd_raw(if moving { "file.move" } else { "file.copy" }, json!({"target": t, "dest": dest.to_json(), "mode": mode}))
                })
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
            Dialog::Pack { name, zip } => {
                let mut name = name.trim().to_owned();
                let ext = if zip { ".zip" } else { ".tar.gz" };
                if !name.to_ascii_lowercase().ends_with(ext) {
                    if let Some(stem) = name.strip_suffix(".zip").or_else(|| name.strip_suffix(".tar.gz")) {
                        name = stem.to_owned();
                    }
                    name.push_str(ext);
                }
                self.cmd_raw("archive.pack", json!({"target": t, "name": name, "format": if zip { "zip" } else { "tar.gz" }}))
            }
            Dialog::Unpack { dest, subdir } => self
                .engine
                .user_location(dest.trim())
                .and_then(|dest| self.cmd_raw("archive.unpack", json!({"target": t, "dest": dest.to_json(), "subdir": subdir}))),
            Dialog::ZipWrite => {
                self.engine.set_zip_write(true);
                Ok(json!({}))
            }
            Dialog::Hotlist | Dialog::AccessPolicy => Ok(json!({})),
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
        let Some(dir) = self.tab(self.active()).location.clone() else { return };
        let loc = match self.engine.child_location(&dir, &e.name) {
            Ok(l) => l,
            Err(err) => {
                self.status = Some(err.message);
                return;
            }
        };
        // Local files and archive entries alike, read off the UI thread (FC-VFS-01).
        let task = self.engine.read_task(loc, VIEWER_LIMIT);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(task().map_err(|e| e.message));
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
        if self.show_keys {
            return;
        }
        if self.multi_rename.is_some() {
            if Self::key(ctx, Modifiers::NONE, Key::Escape) {
                self.multi_rename = None;
            }
            return;
        }
        if self.dialog.is_none() && self.path_edit.iter().any(Option::is_some) {
            if Self::key(ctx, Modifiers::NONE, Key::Escape) {
                self.path_edit = [None, None];
                ctx.memory_mut(|m| m.stop_text_input());
            }
            return;
        }
        if self.dialog == Some(Dialog::Hotlist) {
            let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            if let Some(i) = digits.iter().position(|k| Self::key(ctx, Modifiers::NONE, *k)) {
                self.open_bookmark(i);
            } else if Self::key(ctx, Modifiers::NONE, Key::A) {
                self.add_bookmark();
            } else if Self::key(ctx, Modifiers::NONE, Key::Escape) || Self::key(ctx, Modifiers::COMMAND, Key::D) {
                self.dialog = None;
            }
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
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
        } else if Self::key(ctx, C, Key::I) {
            self.open_access_policy();
        } else if Self::key(ctx, C, Key::M) {
            self.start_multi_rename();
        } else if Self::key(ctx, C, Key::D) {
            self.dialog = Some(Dialog::Hotlist);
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
        } else if Self::key(ctx, A, Key::F5) {
            self.start_pack();
        } else if Self::key(ctx, A, Key::F9) {
            self.start_unpack();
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

    // --- look ----------------------------------------------------------------------------

    /// Resolves the palette for the chosen theme and mode, and applies it when it changes.
    fn update_look(&mut self, ctx: &egui::Context) {
        if !self.fonts_installed {
            theme::install_fonts(ctx);
            self.fonts_installed = true;
        }
        let dark = match self.mode {
            ModePref::Dark => true,
            ModePref::Light => false,
            ModePref::System => ctx.system_theme().is_none_or(|t| t == egui::Theme::Dark),
        };
        let key = (self.theme_id.clone(), dark);
        if self.applied.as_ref() == Some(&key) {
            return;
        }
        let base = theme::base_palette(dark);
        self.palette = self.themes.iter().find(|t| t.id == self.theme_id).and_then(|t| t.palette(dark, &base)).unwrap_or(base);
        theme::apply(ctx, &self.palette);
        self.applied = Some(key);
    }

    /// Appearance and theme from the settings (FC-SET-02).
    pub fn load_look_settings(&mut self) {
        match self.engine.setting("appearance").and_then(|v| v.as_str().map(str::to_owned)).as_deref() {
            Some("dark") => self.mode = ModePref::Dark,
            Some("light") => self.mode = ModePref::Light,
            _ => self.mode = ModePref::System,
        }
        if let Some(t) = self.engine.setting("theme").and_then(|v| v.as_str().map(str::to_owned))
            && self.themes.iter().any(|x| x.id == t)
        {
            self.theme_id = t;
        }
    }

    /// Saves the current appearance and theme as settings.
    fn save_look(&mut self) {
        let mode = match self.mode {
            ModePref::System => "system",
            ModePref::Dark => "dark",
            ModePref::Light => "light",
        };
        let theme = self.theme_id.clone();
        let _ = self.cmd_raw("settings.set", json!({"key": "appearance", "value": mode}));
        let _ = self.cmd_raw("settings.set", json!({"key": "theme", "value": theme}));
    }

    /// Called once when the window closes: the session is saved for the next start.
    pub fn before_exit(&mut self) {
        let _ = self.cmd_raw("session.save", json!({}));
    }

    pub fn set_theme(&mut self, id: &str) {
        self.theme_id = id.to_owned();
    }

    pub fn set_mode(&mut self, mode: ModePref) {
        self.mode = mode;
    }

    pub fn set_time_zone(&mut self, tz: TimeZone) {
        self.time_zone = tz;
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    // --- drawing -------------------------------------------------------------------------

    /// One frame. The host calls it from `egui::Context::run_ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.update_look(&ctx);
        self.handle_keys(&ctx);
        let p = self.palette;
        let chrome = egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(10, 6));
        egui::Panel::top("fc-menu").frame(chrome).show_separator_line(false).show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("fc-keys")
            .frame(chrome.inner_margin(egui::Margin::symmetric(12, 8)))
            .show_separator_line(false)
            .show(ui, |ui| self.key_bar(ui));
        egui::Panel::bottom("fc-status")
            .frame(chrome.stroke(egui::Stroke::new(1.0, p.border)))
            .show_separator_line(false)
            .show(ui, |ui| self.status_line(ui));
        if !self.operations.is_empty() {
            egui::Panel::bottom("fc-ops").frame(chrome).show_separator_line(false).show(ui, |ui| self.operations_strip(ui));
        }
        egui::Frame::new().fill(p.background).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let gap = 12.0;
            let width = ((ui.available_width() - gap) / 2.0).floor();
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for side in 0..2 {
                    ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::top_down(Align::Min), |ui| {
                        ui.set_width(width);
                        ui.set_min_height(height);
                        ui.push_id(side, |ui| self.panel(ui, side));
                    });
                }
            });
        });
        self.scroll_to_cursor = false;
        self.dialogs(&ctx);
        self.collision_dialog(&ctx);
        self.viewer_window(&ctx);
        self.keys_help(&ctx);
        self.multi_rename_window(&ctx);
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let mut act: Option<&str> = None;
        let mut save_look = false;
        egui::MenuBar::new().ui(ui, |ui| {
            let mut item = |ui: &mut Ui, label: &str, keys: &str, id: &'static str| {
                if ui.add(egui::Button::new(label).shortcut_text(keys)).clicked() {
                    act = Some(id);
                }
            };
            ui.menu_button("File", |ui| {
                item(ui, "New tab", "Ctrl+T", "tab_new");
                item(ui, "Close tab", "Ctrl+W", "tab_close");
                ui.separator();
                item(ui, "View", "F3", "view");
                item(ui, "Copy…", "F5", "copy");
                item(ui, "Move…", "F6", "move");
                item(ui, "Rename…", "Shift+F6", "rename");
                item(ui, "New directory…", "F7", "mkdir");
                item(ui, "Pack…", "Alt+F5", "pack");
                item(ui, "Unpack…", "Alt+F9", "unpack");
                item(ui, "Move to trash…", "F8", "trash");
                item(ui, "Delete permanently…", "Shift+F8", "delete");
                ui.separator();
                item(ui, "Quit", "F10", "quit");
            });
            ui.menu_button("Edit", |ui| {
                item(ui, "Select all", "+", "sel_all");
                item(ui, "Select none", "-", "sel_none");
                item(ui, "Invert selection", "Num *", "sel_invert");
            });
            ui.menu_button("View", |ui| {
                item(ui, "Brief", "Ctrl+F1", "brief");
                item(ui, "Full", "Ctrl+F2", "full");
                item(ui, "Show hidden files", "Ctrl+H", "hidden");
                ui.separator();
                item(ui, "Sort by name", "Ctrl+F3", "sort_name");
                item(ui, "Sort by extension", "Ctrl+F4", "sort_ext");
                item(ui, "Sort by date", "Ctrl+F5", "sort_date");
                item(ui, "Sort by size", "Ctrl+F6", "sort_size");
                ui.separator();
                ui.menu_button("Appearance", |ui| {
                    for (mode, label) in [(ModePref::System, "Follow system"), (ModePref::Dark, "Dark"), (ModePref::Light, "Light")] {
                        if ui.radio(self.mode == mode, label).clicked() {
                            self.mode = mode;
                            save_look = true;
                        }
                    }
                });
                ui.menu_button("Theme", |ui| {
                    let dark = self.palette.dark;
                    for t in &self.themes {
                        let label = if t.has(dark) { t.name.clone() } else { format!("{} ({} only)", t.name, if dark { "light" } else { "dark" }) };
                        if ui.add_enabled(t.has(dark), egui::Button::selectable(t.id == self.theme_id, label)).clicked() {
                            self.theme_id = t.id.clone();
                            save_look = true;
                        }
                    }
                });
            });
            ui.menu_button("Go", |ui| {
                item(ui, "Back", "Alt+Left", "back");
                item(ui, "Forward", "Alt+Right", "forward");
                item(ui, "Up", "Backspace", "up");
                item(ui, "Home", "", "home");
                item(ui, "Refresh", "Ctrl+R", "refresh");
                ui.separator();
                item(ui, "Other panel", "Tab", "other");
                item(ui, "Swap panels", "Ctrl+U", "swap");
            });
            ui.menu_button("Bookmarks", |ui| {
                item(ui, "Directory hotlist…", "Ctrl+D", "hotlist");
                item(ui, "Home", "", "home");
            });
            ui.menu_button("Tools", |ui| {
                item(ui, "Swap panels", "Ctrl+U", "swap");
                item(ui, "Multi-Rename…", "Ctrl+M", "multi_rename");
                item(ui, "Recover interrupted operations", "", "recover");
                let on = self.engine.zip_write();
                item(ui, if on { "✓ Writing into ZIP archives" } else { "Allow writing into ZIP archives…" }, "", "zip_write");
            });
            ui.menu_button("Help", |ui| {
                item(ui, "Keyboard", "", "keys");
                ui.label(format!("FileCraft {}", env!("CARGO_PKG_VERSION")));
            });
            // FC-AP-06: one compact, permanent, clickable indicator in every restricted session
            // (also with restrictive_root=false). Detail with Ctrl+I.
            if self.engine.access_policy().is_some() {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let text = RichText::new("RESTRICTED SESSION ▾").font(theme::strong_font(12.0)).color(self.palette.warn);
                    let b = ui.add(egui::Button::new(text).stroke(egui::Stroke::new(1.0, self.palette.warn))).on_hover_text("Access policy (Ctrl+I)");
                    if b.clicked() {
                        act = Some("access_policy");
                    }
                });
            }
        });
        if let Some(a) = act {
            self.menu_action(a);
        }
        if save_look {
            self.save_look();
        }
    }

    fn menu_action(&mut self, a: &str) {
        let side = self.active();
        let t = target(side);
        match a {
            "tab_new" => {
                let mut p = json!({"target": t});
                if let Some(l) = self.tab(side).location.as_ref().map(Location::to_json) {
                    p["location"] = l;
                }
                self.run("tab.open", p);
            }
            "tab_close" if self.engine.session().panels[side].tabs.len() > 1 => {
                let index = self.engine.session().panels[side].active_tab;
                self.run("tab.close", json!({"target": t, "index": index}));
            }
            "view" => self.open_viewer(),
            "access_policy" => self.open_access_policy(),
            "copy" => self.start_transfer(false),
            "move" => self.start_transfer(true),
            "rename" => self.start_rename(),
            "mkdir" => self.dialog = Some(Dialog::Mkdir { name: String::new() }),
            "trash" => self.start_remove(false),
            "delete" => self.start_remove(true),
            "quit" => self.quit_requested = true,
            "sel_all" => self.run("selection.all", json!({"target": t})),
            "sel_none" => self.run("selection.clear", json!({"target": t})),
            "sel_invert" => self.run("selection.invert", json!({"target": t})),
            "brief" => self.view_mode[side] = ViewMode::Brief,
            "full" => self.view_mode[side] = ViewMode::Full,
            "hidden" => {
                let show = !self.tab(side).show_hidden;
                self.run("view.hidden_set", json!({"target": t, "show": show}));
            }
            "sort_name" => self.sort_by("name"),
            "sort_ext" => self.sort_by("extension"),
            "sort_date" => self.sort_by("modified"),
            "sort_size" => self.sort_by("size"),
            "back" => self.run("nav.back", json!({"target": t})),
            "forward" => self.run("nav.forward", json!({"target": t})),
            "up" => self.run("nav.parent", json!({"target": t})),
            "refresh" => self.run("nav.refresh", json!({"target": t})),
            "home" => {
                // In a restricted session "home" is the virtual root (the real home lies outside).
                let home = if self.engine.access_policy().is_some() {
                    self.engine.user_location("/").ok()
                } else {
                    std::env::var_os("HOME").map(|h| Location::Local(filecraft_platform::path_to_raw(Path::new(&h))))
                };
                if let Some(loc) = home {
                    self.run("nav.goto", json!({"target": t, "location": loc.to_json()}));
                }
            }
            "other" => self.focus(1 - side),
            "swap" => {
                self.run("panel.swap", json!({}));
                self.view_mode.swap(0, 1);
            }
            "recover" => {
                let r = self.cmd_raw("operation.recover", json!({}));
                match r {
                    Ok(v) => self.status = Some(format!("{} journal(s) recovered", v["reports"].as_array().map_or(0, Vec::len))),
                    Err(e) => self.status = Some(e.message),
                }
            }
            "keys" => self.show_keys = true,
            "pack" => self.start_pack(),
            "hotlist" => self.dialog = Some(Dialog::Hotlist),
            "multi_rename" => self.start_multi_rename(),
            "unpack" => self.start_unpack(),
            "zip_write" => {
                if self.engine.zip_write() {
                    self.engine.set_zip_write(false);
                } else {
                    self.dialog = Some(Dialog::ZipWrite);
                }
            }
            _ => {}
        }
        self.scroll_to_cursor = true;
    }

    fn key_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut clicked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (k, label) in
                [("F3", "View"), ("F5", "Copy"), ("F6", "Move"), ("F7", "MkDir"), ("F8", "Trash"), ("Shift+F8", "Delete"), ("F10", "Quit")]
            {
                let font = egui::TextStyle::Button.resolve(ui.style());
                let key_font = theme::strong_font(13.0);
                let kw = ui.painter().layout_no_wrap(k.to_owned(), key_font.clone(), p.text).size().x + 14.0;
                let lw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), p.text).size().x;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(kw + lw + 22.0, 32.0), Sense::click());
                let fill = if resp.hovered() { p.hover } else { p.panel };
                ui.painter().rect(rect, 8.0, fill, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                let badge = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 5.0), egui::vec2(kw, 22.0));
                ui.painter().rect(badge, 5.0, p.accent_soft, egui::Stroke::new(1.0, p.accent_border), egui::StrokeKind::Inside);
                ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, k, key_font, p.text);
                ui.painter().text(egui::pos2(badge.right() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, p.text);
                if resp.clicked() {
                    clicked = Some(k);
                }
            }
        });
        match clicked {
            Some("F3") => self.open_viewer(),
            Some("F5") => self.start_transfer(false),
            Some("F6") => self.start_transfer(true),
            Some("F7") => self.dialog = Some(Dialog::Mkdir { name: String::new() }),
            Some("F8") => self.start_remove(false),
            Some("Shift+F8") => self.start_remove(true),
            Some(_) => self.quit_requested = true,
            None => {}
        }
    }

    fn status_line(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
            icons::paint(ui.painter(), "info", r, p.muted);
            ui.add_space(6.0);
            let tab = self.tab(self.active());
            let total = tab.view().len();
            let sel = tab.selection.len();
            let bytes: u64 = tab.entries.iter().filter(|e| tab.selection.contains(&e.name)).filter_map(|e| e.size.known()).sum();
            ui.label(RichText::new(format!("{sel} / {total} selected, {} B", format_size(bytes))).color(p.muted));
            if let Some(q) = &self.quick {
                ui.separator();
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                icons::paint(ui.painter(), "search", r, p.accent);
                ui.label(RichText::new(format!("{q}_")).strong());
            }
            if let Some(s) = &self.status {
                ui.separator();
                ui.label(RichText::new(s).color(p.warn));
            }
        });
    }

    /// A square icon button; disabled ones are drawn faint and do not react.
    fn icon_button(&self, ui: &mut Ui, icon: &str, mirrored: bool, enabled: bool, tip: &str) -> bool {
        let p = self.palette;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
        if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, p.hover);
        }
        let color = if enabled { p.text } else { p.faint.gamma_multiply(0.6) };
        let r = egui::Rect::from_center_size(rect.center(), egui::vec2(20.0, 20.0));
        if mirrored {
            icons::paint_mirrored(ui.painter(), icon, r, color);
        } else {
            icons::paint(ui.painter(), icon, r, color);
        }
        enabled && resp.on_hover_text(tip).clicked()
    }

    fn panel(&mut self, ui: &mut Ui, side: usize) {
        let p = self.palette;
        let active = self.active() == side;
        let border = if active { p.accent_border } else { p.border };
        egui::Frame::new().fill(p.panel).corner_radius(10).stroke(egui::Stroke::new(1.0, border)).inner_margin(egui::Margin::same(8)).show(
            ui,
            |ui| {
                ui.set_min_size(ui.available_size());
                self.panel_inner(ui, side, active);
            },
        );
    }

    fn panel_inner(&mut self, ui: &mut Ui, side: usize, active: bool) {
        let p = self.palette;
        let t = target(side);
        let mut nav: Option<(&str, Value)> = None;
        let mut focus = false;
        // Toolbar: back, forward, up, path, refresh, view mode.
        let (can_back, can_fwd, history, path, rights) = {
            let tab = self.tab(side);
            let path = tab.location.as_ref().map(|l| self.engine.display_location(l)).unwrap_or_default();
            let rights = tab.location.as_ref().and_then(|l| self.engine.access_label(l));
            (
                tab.history_index > 0,
                tab.history_index + 1 < tab.history.len(),
                tab.history.iter().rev().map(|l| self.engine.display_location(l)).collect::<Vec<_>>(),
                path,
                rights,
            )
        };
        let loading = self.tab(side).pending.is_some();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if self.icon_button(ui, "arrow-left", false, can_back, "Back (Alt+Left)") {
                nav = Some(("nav.back", json!({"target": t})));
            }
            if self.icon_button(ui, "arrow-left", true, can_fwd, "Forward (Alt+Right)") {
                nav = Some(("nav.forward", json!({"target": t})));
            }
            if self.icon_button(ui, "arrow-up", false, true, "Up (Backspace)") {
                nav = Some(("nav.parent", json!({"target": t})));
            }
            ui.add_space(4.0);
            let right = 2.0 * 36.0;
            let box_w = (ui.available_width() - right).max(80.0);
            egui::Frame::new()
                .fill(p.sunken)
                .corner_radius(8)
                .stroke(egui::Stroke::new(1.0, p.border))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(box_w - 18.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 22.0), Sense::hover());
                        icons::paint(ui.painter(), "folder", r, p.muted);
                        // FC-AP-06: what this location allows in a restricted session.
                        if let Some(tag) = rights {
                            let color = if tag == "RW" { p.muted } else { p.warn };
                            ui.label(RichText::new(format!("[{tag}]")).font(theme::strong_font(11.0)).color(color))
                                .on_hover_text("Access in this restricted session (Ctrl+I: policy)");
                        }
                        let mut text = self.path_edit[side].clone().unwrap_or_else(|| path.clone());
                        let edit_w = ui.available_width() - 28.0;
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut text)
                                .frame(egui::Frame::NONE)
                                .desired_width(edit_w)
                                .font(egui::TextStyle::Body)
                                .text_color(p.text),
                        );
                        if resp.gained_focus() || resp.has_focus() {
                            self.path_edit[side] = Some(text.clone());
                            focus = true;
                        }
                        if resp.lost_focus() {
                            if ui.input(|i| i.key_pressed(Key::Enter)) {
                                nav = Some(("nav.goto", json!({"target": target(side), "typed": text.trim()})));
                            }
                            self.path_edit[side] = None;
                        }
                        let (r, chev) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
                        icons::paint(ui.painter(), "chevron-down", r.shrink(2.0), if chev.hovered() { p.text } else { p.muted });
                        egui::Popup::menu(&chev).show(|ui| {
                            if history.is_empty() {
                                ui.label(RichText::new("No history yet").color(p.faint));
                            }
                            for h in history.iter().take(20) {
                                if ui.button(h).clicked() {
                                    nav = Some(("nav.goto", json!({"target": target(side), "typed": h})));
                                }
                            }
                        });
                    });
                });
            if self.icon_button(ui, "refresh-cw", false, !loading, "Refresh (Ctrl+R)") {
                nav = Some(("nav.refresh", json!({"target": t})));
            }
            let brief = self.view_mode[side] == ViewMode::Brief;
            if self.icon_button(ui, if brief { "layout-grid" } else { "list" }, false, true, "Full / Brief (Ctrl+F1, Ctrl+F2)") {
                self.view_mode[side] = if brief { ViewMode::Full } else { ViewMode::Brief };
                focus = true;
            }
        });
        // Tabs, only when there is more than one.
        let mut clicked_tab = None;
        {
            let panel = &self.engine.session().panels[side];
            if panel.tabs.len() > 1 {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (i, tab) in panel.tabs.iter().enumerate() {
                        let name = tab.location.as_ref().map(|l| {
                            let d = self.engine.display_location(l);
                            d.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/").to_owned()
                        });
                        if ui.add(egui::Button::selectable(i == panel.active_tab, name.unwrap_or_else(|| "…".into()))).clicked() {
                            clicked_tab = Some(i);
                        }
                    }
                });
            }
        }
        ui.add_space(6.0);
        let tab = {
            let panel = &self.engine.session().panels[side];
            &panel.tabs[panel.active_tab]
        };
        let view = tab.rows(self.engine.parent_row());
        let cursor = tab.cursor.clone();
        let selection = tab.selection.clone();
        let sort = tab.sort;
        let mode = self.view_mode[side];
        let row_h = 30.0;
        let icon_w = 22.0;
        let mut clicked: Option<(RawPath, bool, bool)> = None; // name, double, toggle
        let mut sort_click: Option<&str> = None;
        let scroll = self.scroll_to_cursor && active;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let marked = p.warn;
        let row_color = |is_sel: bool, is_cursor: bool| {
            if is_sel {
                marked
            } else if is_cursor && active {
                p.selected_text
            } else {
                p.muted
            }
        };
        let paint_cursor = |ui: &Ui, rect: egui::Rect| {
            if active {
                ui.painter().rect(rect, 8.0, p.selected, egui::Stroke::new(1.0, p.accent_border), egui::StrokeKind::Inside);
            } else {
                ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            }
        };
        if mode == ViewMode::Full {
            let w = ui.available_width();
            let cols = [w - (70.0 + 110.0 + 150.0), 70.0, 110.0, 150.0];
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), Sense::click());
            let hfont = theme::strong_font(14.0);
            let mut x = rect.left();
            for (i, (label, key)) in [("Name", "name"), ("Ext", "extension"), ("Size", "size"), ("Date", "modified")].into_iter().enumerate() {
                let (anchor, pos) = match i {
                    0 => (egui::Align2::LEFT_CENTER, x + 14.0),
                    2 => (egui::Align2::RIGHT_CENTER, x + cols[2] - 12.0),
                    _ => (egui::Align2::LEFT_CENTER, x + 4.0),
                };
                let g = ui.painter().layout_no_wrap(label.to_owned(), hfont.clone(), p.muted);
                let tw = g.size().x;
                let text_rect = anchor.anchor_size(egui::pos2(pos, rect.center().y), g.size());
                ui.painter().galley(text_rect.min, g, p.muted);
                if sort.key.as_str() == key {
                    let r = egui::Rect::from_center_size(egui::pos2(text_rect.right() + 10.0, rect.center().y), egui::vec2(14.0, 14.0));
                    icons::paint(ui.painter(), if sort.descending { "arrow-down" } else { "arrow-up" }, r, p.muted);
                }
                let _ = tw;
                if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| q.x >= x && q.x < x + cols[i]) {
                    sort_click = Some(key);
                }
                x += cols[i];
            }
            let y = rect.bottom() + 2.0;
            ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], egui::Stroke::new(1.0, p.divider));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, view.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let first = range.start;
                for (k, e) in view[range].iter().enumerate() {
                    let name = e.name.display_lossy();
                    let (stem, ext) = split_ext(&name, e.kind);
                    let is_cursor = cursor.as_ref() == Some(&e.name);
                    let is_sel = selection.contains(&e.name);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                    if (first + k) % 2 == 1 {
                        ui.painter().rect_filled(rect, 6.0, p.row_alt);
                    }
                    if resp.hovered() && !is_cursor {
                        ui.painter().rect_filled(rect, 6.0, p.hover);
                    }
                    if is_cursor {
                        paint_cursor(ui, rect);
                        if scroll {
                            ui.scroll_to_rect(rect, None);
                        }
                    }
                    let color = row_color(is_sel, is_cursor);
                    let painter = ui.painter_at(rect);
                    let y = rect.center().y;
                    let up = is_parent_row(&e.name);
                    let ir = egui::Rect::from_center_size(egui::pos2(rect.left() + 14.0 + icon_w / 2.0, y), egui::vec2(icon_w, icon_w));
                    paint_row_icon(&painter, &name, e.kind, up, ir, &p);
                    let shown = if up {
                        "[..]".to_owned()
                    } else if e.kind == EntryKind::Dir {
                        format!("[{stem}]")
                    } else {
                        stem.to_owned()
                    };
                    let name_rect =
                        egui::Rect::from_min_max(egui::pos2(ir.right() + 10.0, rect.top()), egui::pos2(rect.left() + cols[0] - 6.0, rect.bottom()));
                    painter.with_clip_rect(name_rect).text(egui::pos2(name_rect.left(), y), egui::Align2::LEFT_CENTER, shown, font.clone(), color);
                    let mut x = rect.left() + cols[0];
                    painter.text(egui::pos2(x + 4.0, y), egui::Align2::LEFT_CENTER, ext, font.clone(), color);
                    x += cols[1] + cols[2];
                    let size = match e.kind {
                        EntryKind::Dir => "<DIR>".to_owned(),
                        _ => e.size.known().map(format_size).unwrap_or_default(),
                    };
                    painter.text(egui::pos2(x - 12.0, y), egui::Align2::RIGHT_CENTER, size, font.clone(), color);
                    let date = e.modified_ns.known().map(|ns| format_time_in(ns, &self.time_zone)).unwrap_or_default();
                    painter.text(egui::pos2(x + 4.0, y), egui::Align2::LEFT_CENTER, date, font.clone(), color);
                    if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                        let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                        clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                    }
                }
            });
        } else {
            // Brief: names in columns, column-major, like TC.
            let col_w = 220.0;
            let rows = ((ui.available_height() / row_h).floor() as usize).max(1);
            let cols = view.len().div_ceil(rows);
            egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                    for c in 0..cols {
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            for e in view.iter().skip(c * rows).take(rows) {
                                let is_cursor = cursor.as_ref() == Some(&e.name);
                                let is_sel = selection.contains(&e.name);
                                let name = e.name.display_lossy();
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(col_w, row_h), Sense::click());
                                if resp.hovered() && !is_cursor {
                                    ui.painter().rect_filled(rect, 6.0, p.hover);
                                }
                                if is_cursor {
                                    paint_cursor(ui, rect);
                                    if scroll {
                                        resp.scroll_to_me(Some(Align::Center));
                                    }
                                }
                                let painter = ui.painter_at(rect);
                                let ir = egui::Rect::from_center_size(
                                    egui::pos2(rect.left() + 8.0 + icon_w / 2.0, rect.center().y),
                                    egui::vec2(icon_w, icon_w),
                                );
                                paint_row_icon(&painter, &name, e.kind, is_parent_row(&e.name), ir, &p);
                                let shown = if e.kind == EntryKind::Dir { format!("[{name}]") } else { name };
                                painter.text(
                                    egui::pos2(ir.right() + 8.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    shown,
                                    font.clone(),
                                    row_color(is_sel, is_cursor),
                                );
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
        if focus || nav.is_some() || clicked.is_some() || sort_click.is_some() || clicked_tab.is_some() {
            self.focus(side);
        }
        if let Some((c, params)) = nav {
            // Typed paths (address bar, history) go through the engine: virtual when restricted.
            match params.get("typed").and_then(Value::as_str).map(str::to_owned) {
                Some(typed) => match self.engine.user_location(&typed) {
                    Ok(loc) => self.run(c, json!({"target": params["target"].clone(), "location": loc.to_json()})),
                    Err(e) => self.report(Err(e)),
                },
                None => self.run(c, params),
            }
            self.scroll_to_cursor = true;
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

    fn keys_help(&mut self, ctx: &egui::Context) {
        if !self.show_keys {
            return;
        }
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-keys-help")).show(ctx, |ui| {
            ui.heading("Keyboard");
            egui::Grid::new("keys").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                for (k, what) in KEYS {
                    ui.label(RichText::new(*k).font(theme::strong_font(13.5)));
                    ui.label(*what);
                    ui.end_row();
                }
            });
            if ui.button("Close (Esc)").clicked() {
                close = true;
            }
        });
        if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.show_keys = false;
        }
    }

    fn hotlist(&mut self, ctx: &egui::Context) {
        let list = self.bookmarks();
        let mut open = None;
        let mut remove = None;
        let mut add = false;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-hotlist")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading("Directory hotlist");
            if list.is_empty() {
                ui.label(RichText::new("No saved directories yet.").color(self.palette.faint));
            }
            egui::Grid::new("hotlist").num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
                for (i, b) in list.iter().enumerate() {
                    let key = if i < 9 { format!("{}", i + 1) } else { String::new() };
                    ui.label(RichText::new(key).font(theme::strong_font(13.0)));
                    let shown = format!(
                        "{}   {}",
                        b["label"].as_str().unwrap_or("?"),
                        Location::from_json(&b["location"]).map(|l| self.engine.display_location(&l)).unwrap_or_default()
                    );
                    if ui.button(shown).clicked() {
                        open = Some(i);
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = b["id"].as_str().map(str::to_owned);
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                add = ui.button("Add current directory (A)").clicked();
                close = ui.button("Close (Esc)").clicked();
            });
        });
        if let Some(i) = open {
            self.open_bookmark(i);
        } else if let Some(id) = remove {
            self.run("bookmark.remove", json!({"id": id}));
        } else if add {
            self.add_bookmark();
        } else if close {
            self.dialog = None;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.dialog == Some(Dialog::Hotlist) {
            self.hotlist(ctx);
            return;
        }
        if self.dialog == Some(Dialog::AccessPolicy) {
            self.access_policy_window(ctx);
            return;
        }
        let what = self.selection_label().unwrap_or_default();
        let in_archive = self.in_archive();
        let Some(dialog) = self.dialog.as_mut() else { return };
        let mut ok = false;
        let mut cancel = false;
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
                Dialog::Remove { permanent, what } if in_archive => {
                    let _ = permanent;
                    ui.heading("Delete from archive");
                    ui.label(format!("Delete {what} from the ZIP archive? This cannot be undone."));
                }
                Dialog::Remove { permanent, what } => {
                    ui.heading(if *permanent { "Delete permanently" } else { "Move to trash" });
                    ui.label(if *permanent { format!("Delete {what}? This cannot be undone.") } else { format!("Move {what} to the trash?") });
                }
                Dialog::Pack { name, zip } => {
                    ui.heading("Pack");
                    ui.label(format!("{what} into a new archive in the other panel:"));
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                    ui.horizontal(|ui| {
                        ui.radio_value(zip, true, "ZIP");
                        ui.radio_value(zip, false, "TAR.GZ");
                    });
                }
                Dialog::Unpack { dest, subdir } => {
                    ui.heading("Unpack");
                    ui.label(format!("{what} to:"));
                    ui.add(egui::TextEdit::singleline(dest).desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(subdir, "Into a subdirectory named after the archive");
                }
                Dialog::Hotlist | Dialog::AccessPolicy => {}
                Dialog::ZipWrite => {
                    ui.heading("Allow writing into ZIP archives?");
                    ui.label(
                        "Every change rewrites the whole archive next to the original and then replaces it. \
                         Large archives take time and need free space for a full copy. TAR, TAR.GZ and \
                         archives inside archives stay read-only.",
                    );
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

    /// FC-AP-06: read-only detail of the access policy. Lists of any length scroll; only the
    /// visible rows are laid out (thousands of grants stay cheap), long paths scroll sideways.
    fn access_policy_window(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        let Some(rows) = &self.access_rows else {
            self.dialog = None;
            return;
        };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-access-policy")).show(ctx, |ui| {
            ui.set_min_width(480.0);
            ui.set_max_width(720.0);
            ui.heading("Access Policy");
            egui::Grid::new("fc-access-summary").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("ROOT").font(theme::strong_font(13.0)));
                ui.add(egui::Label::new(&rows.root).wrap_mode(egui::TextWrapMode::Wrap));
                ui.end_row();
                ui.label(RichText::new("READ").font(theme::strong_font(13.0)));
                ui.label(&rows.read_mode);
                ui.end_row();
                ui.label(RichText::new("WRITE").font(theme::strong_font(13.0)));
                ui.label(&rows.write_mode);
                ui.end_row();
                ui.label(RichText::new("RESTRICTIVE ROOT").font(theme::strong_font(13.0)));
                ui.label(if rows.restrictive { "TRUE" } else { "FALSE" });
                ui.end_row();
            });
            ui.label(RichText::new("Write implies read. The policy is fixed for this session.").color(p.muted));
            if !rows.rows.is_empty() {
                ui.separator();
                let row_h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
                egui::ScrollArea::both().id_salt("fc-access-rows").max_height(320.0).auto_shrink([false, true]).show_rows(
                    ui,
                    row_h,
                    rows.rows.len(),
                    |ui, range| {
                        for (kind, path, note) in &rows.rows[range] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(*kind).color(p.muted).monospace());
                                ui.add(egui::Label::new(path.as_str()).wrap_mode(egui::TextWrapMode::Extend));
                                if !note.is_empty() {
                                    ui.label(RichText::new(format!("[{note}]")).color(p.warn));
                                }
                            });
                        }
                    },
                );
            }
            close = ui.button("Close (Esc)").clicked();
        });
        if close {
            self.dialog = None;
        }
        if self.dialog.is_none() {
            self.access_rows = None;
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
        // The place comes as a structured subject (review P2), shown as the session shows paths.
        let subject = filecraft_model::Location::from_json(&d["subject"]).ok().map(|l| self.engine.display_location(&l));
        let mut answer: Option<String> = None;
        let mut apply = self.apply_to_rest;
        egui::Modal::new(egui::Id::unique("fc-collision")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading("Target exists");
            if let Some(s) = &subject {
                ui.monospace(s);
            }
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
