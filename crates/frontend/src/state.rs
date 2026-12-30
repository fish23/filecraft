//! Presentation state over the engine, shared by every interactive frontend (D-32 P8).
//!
//! [`Frontend`] owns the engine and everything a frontend shows besides pixels or cells: which
//! dialog is open and what is typed in it, quick search, the collision answer, the Multi-Rename
//! tool, the viewer, the hotlist, the access policy detail. Keys arrive through [`Input`] and
//! the [`KEYMAP`]; menus and buttons send [`Action`]s. Everything that changes files or panels
//! goes through engine commands, exactly as CLI/MCP would send them (FC-ARC-10).

use std::path::Path;

use filecraft_engine::{COLUMN_WIDTH, Column, Engine, FilterKind, Tab, color_of, is_parent_row};
use filecraft_model::{CommandEnvelope, Entry, EntryKind, FcError, Location, RawPath, ResponseEnvelope, put_raw_field};
use filecraft_platform::TimeZone;
use serde_json::{Map, Value, json};

use crate::keys::{Action, Input, Key, Mods};
use crate::review::human_size;

/// How many rows PgUp/PgDn move.
pub const PAGE: i64 = 20;

pub use filecraft_engine::ViewMode;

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
    /// Quit while a program runs in the built-in terminal (D-48)?
    QuitRunning,
    /// Alt+W (D-55): how to serve the active panel's directory ([`crate::web`]).
    WebServer {
        on: [bool; 3],
        port: String,
        row: usize,
        /// `directory`, `archive` or `git`.
        source: String,
        /// The size of the copy that the next Enter confirms.
        large: Option<u64>,
    },
    /// The addresses of the running web server.
    WebInfo,
    /// Tools → Keys… ([`crate::keymap`]).
    Keys {
        cursor: usize,
        filter: String,
        ask: Option<crate::keymap::KeyAsk>,
        note: Option<String>,
    },
    /// Tools → Terminal settings… and Associations… ([`crate::settings_dialog`]).
    Settings {
        title: &'static str,
        cursor: usize,
        rows: Vec<crate::settings_dialog::SettingRow>,
        error: Option<String>,
    },
    /// A copy or move that does not fit, but would when written over the old files (D-50).
    FullDisk {
        moving: bool,
        sources: Vec<Value>,
        dest: Value,
        needed: u64,
        free: u64,
        agreed: bool,
    },
    /// Confirms switching on writing into ZIP archives (D-27).
    ZipWrite,
    /// Ctrl+D: bookmarks by name (FC-SET-01, D-39); the cursor, `/` search and detail are in
    /// [`Frontend::hotlist`].
    Hotlist,
    /// Ctrl+B (D-39): a name and, optionally, a public Git address; without one the bookmark is
    /// the active panel's place. Tab, Up or Down switch the field.
    BookmarkAdd {
        label: String,
        url: String,
        on_url: bool,
    },
    /// The `+` and `-` keys (D-43): select or unselect by mask: `*`, `abc.*`, several split by
    /// `;` or spaces, and empty means `*`. F2 takes directories too.
    SelectMask {
        mask: String,
        select: bool,
        dirs: bool,
    },
    /// Alt+C on a Git panel (G.0R step 3b): branches, tags and commits, narrowed by typing;
    /// Enter shows the row's commit.
    GitCommits {
        query: String,
        cursor: usize,
    },
    /// Alt+G (G.0R step 3c): Git mounts and caches; Enter open, P prefetch the active panel's
    /// directory, U unmount, Del twice remove the cache.
    GitMounts {
        cursor: usize,
        confirm: bool,
    },
    /// Alt+F1 / Alt+F2 (D-44): the virtual drives (bookmarks with a letter C to Z) for panel
    /// `side`; a letter or Enter opens one.
    Drives {
        side: usize,
        cursor: usize,
    },
    /// Ctrl+G (G.0R step 3): a Git address (SSH or anonymous HTTPS) and, for HTTPS, an optional
    /// CA file to trust; Tab, Up or Down switch the field.
    GitMount {
        url: String,
        ca_file: String,
        on_ca: bool,
    },
    /// Ctrl+I or the RESTRICTED SESSION indicator: the session's access policy, read-only (FC-AP-06).
    AccessPolicy,
    /// F4 on a file inside an archive (D-34 c): copy it to the other panel to edit it there?
    EditCopy {
        what: String,
    },
    /// Shift+Enter: the program to open the file with (a command line, split without a shell),
    /// and whether to always open files like it so.
    OpenWith {
        command: String,
        always: bool,
    },
    /// Smart Open of a program while `open.confirm_execute` is on (D-34 a): run it?
    Execute {
        what: String,
    },
    /// Ctrl+L: a path to go to; Up/Down pick from the panel's history (newest first).
    GoTo {
        path: String,
        pick: Option<usize>,
    },
    /// Ctrl+F: what the panel shows (FC-VIEW-03).
    Filter {
        mask: String,
        kind: Option<FilterKind>,
    },
    /// The columns of Custom Columns in order; `cursor` is the row being changed (FC-VIEW-02).
    Columns {
        columns: Vec<Column>,
        cursor: usize,
    },
    /// Tools → Toolbar…: every button, the shown ones first in their order (FC-UX-01).
    Toolbar {
        cursor: usize,
        items: Vec<crate::ux::ToolItem>,
    },
    /// Shift+F10: actions for the entry under the cursor.
    Context {
        cursor: usize,
        title: String,
        items: Vec<(&'static str, Action)>,
    },
    /// View → Themes…: the themes; the one under the cursor is previewed (FC-THM-03).
    Themes {
        cursor: usize,
        rows: Vec<crate::themes::ThemeRow>,
    },
    /// The token editor of a user theme; `value` is the text of the row under the cursor.
    ThemeEdit {
        id: String,
        dark: bool,
        cursor: usize,
        value: String,
        rows: Vec<crate::themes::EditRow>,
    },
    /// The path of a theme file to import, or to export `export` to.
    ThemeFile {
        export: Option<String>,
        path: String,
    },
    /// Commit or discard of the reviewed sandbox: the whole sandbox, confirmed by its typed ID.
    ReviewConfirm {
        commit: bool,
        typed: String,
    },
}

impl Dialog {
    /// The dialog's text field, if it has one (a frontend without text widgets edits it here).
    pub fn field_mut(&mut self) -> Option<&mut String> {
        match self {
            Dialog::Transfer { dest, .. } | Dialog::Unpack { dest, .. } => Some(dest),
            Dialog::Mkdir { name } | Dialog::Rename { name, .. } | Dialog::Pack { name, .. } => Some(name),
            Dialog::GoTo { path, .. } => Some(path),
            Dialog::ReviewConfirm { typed, .. } => Some(typed),
            Dialog::OpenWith { command, .. } => Some(command),
            Dialog::Filter { mask, .. } => Some(mask),
            Dialog::BookmarkAdd { label, url, on_url } => Some(if *on_url { url } else { label }),
            Dialog::GitMount { url, ca_file, on_ca } => Some(if *on_ca { ca_file } else { url }),
            Dialog::SelectMask { mask, .. } => Some(mask),
            Dialog::GitCommits { query, .. } => Some(query),
            Dialog::ThemeEdit { value, .. } => Some(value),
            Dialog::Settings { cursor, rows, .. } => rows.get_mut(*cursor).filter(|r| r.typed()).map(|r| &mut r.value),
            Dialog::ThemeFile { path, .. } => Some(path),
            Dialog::WebServer { port, row, .. } => (*row == crate::WEB_PORT_ROW).then_some(port),
            Dialog::Columns { .. } | Dialog::Themes { .. } | Dialog::Toolbar { .. } | Dialog::Context { .. } => None,
            Dialog::Remove { .. }
            | Dialog::ZipWrite
            | Dialog::WebInfo
            | Dialog::QuitRunning
            | Dialog::FullDisk { .. }
            | Dialog::Keys { .. }
            | Dialog::Hotlist
            | Dialog::Drives { .. }
            | Dialog::GitMounts { .. }
            | Dialog::AccessPolicy
            | Dialog::Execute { .. }
            | Dialog::EditCopy { .. } => None,
        }
    }
}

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
    pub show_results: bool,
}

/// Upper/lowercase choices of Multi-Rename: engine id and label.
pub const CASES: [(&str, &str); 5] = [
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

pub use crate::viewer::Viewer;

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

/// The type choice of the filter dialog.
pub fn kind_label(kind: Option<FilterKind>) -> &'static str {
    match kind {
        None => "all entries",
        Some(FilterKind::File) => "files only",
        Some(FilterKind::Dir) => "directories only",
        Some(FilterKind::Link) => "links only",
    }
}

/// The header of a column.
pub fn column_label(key: &str) -> &'static str {
    match key {
        "name" => "Name",
        "extension" => "Extension",
        "size" => "Size",
        "modified" => "Date",
        _ => "Permissions",
    }
}

pub fn side_name(i: usize) -> &'static str {
    if i == 0 { "left" } else { "right" }
}

/// A letter A to Z pressed as a key or typed as text (D-44: drive letters).
fn typed_letter(input: &mut dyn Input) -> Option<char> {
    if let Some(c) = ('a'..='z').find(|&c| input.consume(Mods::NONE, Key::Char(c)) || input.consume(Mods::SHIFT, Key::Char(c))) {
        return Some(c);
    }
    let text = input.take_text(&mut |t| t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()));
    text.chars().next()
}

pub fn target(i: usize) -> Value {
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

/// A size for a column of `width` cells: all the digits if they fit, otherwise 1024-based `K`,
/// `M`, `G`... like Midnight Commander. A number is never cut.
pub fn fit_size(n: u64, width: usize) -> String {
    let full = format_size(n);
    if full.chars().count() <= width {
        return full;
    }
    let (mut v, mut unit) = (n as f64 / 1024.0, 'K');
    for next in ['M', 'G', 'T', 'P', 'E'] {
        // 1023.5 would print as 1024.
        if v < 1023.5 {
            break;
        }
        v /= 1024.0;
        unit = next;
    }
    let short = if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{}{unit}", short.trim_end_matches(".0"))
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

pub fn is_archive(name: &RawPath) -> bool {
    filecraft_engine::archive_format(name.as_bytes())
}

/// Name and extension columns (directories have no extension).
pub fn split_ext(name: &str, kind: EntryKind) -> (&str, &str) {
    if kind == EntryKind::Dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

fn finished(state: Option<&str>) -> bool {
    matches!(state, Some("completed" | "failed" | "cancelled" | "partial" | "recovery_required"))
}

/// The bookmark list's state (D-39): cursor row, `/` search text, detail of the row shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hotlist {
    pub cursor: usize,
    pub filter: Option<String>,
    pub detail: bool,
    /// F2 (D-44): the next letter C to Z becomes the drive of the row, Delete takes it away.
    pub assign: bool,
}

pub struct Frontend {
    engine: Engine,
    pub hotlist: Hotlist,
    next_request: u64,
    pub view_mode: [ViewMode; 2],
    pub(crate) tree: [crate::tree::TreeState; 2],
    /// Quick search buffer (TC: type letters to jump).
    pub quick: Option<String>,
    pub dialog: Option<Dialog>,
    pub viewer: Option<Viewer>,
    /// F3 on a picture in a graphical frontend (D-42 c).
    pub picture: Option<crate::picture::PictureView>,
    /// Last error or notice, shown in the status line.
    pub status: Option<String>,
    /// Cached `operation.list`, refreshed after every pump.
    pub operations: Vec<Value>,
    /// Finished operations already reported in the status line (D-43).
    reported_ops: std::collections::BTreeSet<u64>,
    last_summary: Option<String>,
    /// Text for the clipboard, until the frontend takes it.
    pub(crate) clipboard: Option<String>,
    /// The keys in effect (FC-UX-03).
    pub(crate) keymap: crate::keymap::Keymap,
    /// The mounted disks as of the last Alt+F1 or Alt+F2.
    mounts: Vec<Value>,
    /// "Apply to all remaining" in the collision dialog.
    pub apply_to_rest: bool,
    /// The last answered decision: the cached operation list can still show it until the worker
    /// picks the answer up, and it must not be offered (or answered) twice.
    answered: Option<(u64, u64)>,
    /// Operations cancelled from here: their decision is not offered while the worker winds down.
    cancelling: Vec<u64>,
    pub quit_requested: bool,
    pub(crate) web: Option<crate::web::WebRunning>,
    pub(crate) measurements: Vec<crate::measure::Measurement>,
    /// This frontend is a terminal: programs run in it, in the foreground (the TUI sets it).
    pub terminal: bool,
    /// Ctrl+O handed a shell to the terminal frontend (D-39): it returns on `exit`, no pause.
    pub shell_handoff: bool,
    /// The built-in terminal (D-48) starts its shell through this program (`filecraft` itself);
    /// `None`: this program has no terminal.
    pub terminal_helper: Option<std::path::PathBuf>,
    pub(crate) term: crate::terminal::Pane,
    pub(crate) line: crate::cmdline::CommandLine,
    /// The cursor moved: the frontend brings it into view on the next frame.
    pub scroll_to_cursor: bool,
    /// Help → Keyboard is open.
    pub show_keys: bool,
    /// What was typed into it, and the rows to scroll by since the frontend last drew it.
    pub help_filter: String,
    pub help_step: i64,
    pub(crate) split: crate::split::Split,
    /// The open Multi-Rename tool.
    pub multi_rename: Option<MultiRename>,
    /// Zone of the dates in the panels (`TZ`, else `/etc/localtime`), read once at start.
    time_zone: TimeZone,
    /// The access policy detail, built once when opened (large grant lists are not rebuilt per frame).
    policy_rows: Option<AccessRows>,
    /// The open Change Review (FC.10), the sandbox it waits for, and when it last looked.
    pub(crate) review: Option<crate::review::Review>,
    pub(crate) review_wait: Option<String>,
    pub(crate) review_poll: Option<std::time::Instant>,
    /// A worker reads this sandbox for a review (FC-SBCR-09).
    pub(crate) review_opening: Option<(String, std::sync::mpsc::Receiver<Result<filecraft_engine::ReviewReady, FcError>>)>,
    /// `view.colors` as last read: asked for every visible row, so it is not read per row.
    colors: Value,
    /// Row height, icon size, thumbnail size (`view.*` settings).
    sizes: (f32, f32, f32),
    /// Started with `--review`: closing the review ends the program.
    pub review_exit: bool,
    /// Ctrl+Q: the panel that is not active previews the cursor entry of the active one.
    pub quick_view: bool,
    /// FC-UX-07: nothing of the person's is read or written, nothing is started; both frontends
    /// say so all the time.
    pub safe_mode: bool,
    /// What draws the window (FC-UX-06), for the key reference and the log.
    pub renderer: Option<&'static str>,
    /// Pictures are decoded and shown; off in safe mode (FC-UX-07).
    pub previews: bool,
    /// Entries per row of each panel's thumbnail grid (the graphical frontend sets it).
    pub grid_columns: [usize; 2],
    pub(crate) pictures: crate::previews::Pictures,
    pub(crate) preview: Option<crate::previews::Preview>,
    /// What was previewed when the theme list opened (Escape returns to it).
    pub(crate) theme_before: Option<String>,
    /// The `toolbar` setting as last read.
    pub(crate) toolbar: Vec<(Action, &'static str)>,
    /// The Git indicators by mount and commit (G.0R step 3).
    pub(crate) git_labels: crate::git::GitLabels,
    /// The lists the Git dialogs show (G.0R steps 3b, 3c).
    pub(crate) git_lists: crate::git::GitLists,
    /// D-46: the bookmark (panel, id) that Mount Git asks about.
    pub(crate) git_bookmark_pending: Option<(usize, String)>,
}

impl Frontend {
    pub fn new(mut engine: Engine) -> Frontend {
        engine.set_keymap_defaults(crate::keymap::defaults());
        let mut fe = Frontend {
            engine,
            next_request: 1,
            view_mode: [ViewMode::Full; 2],
            tree: Default::default(),
            quick: None,
            dialog: None,
            hotlist: Hotlist::default(),
            git_labels: Default::default(),
            git_lists: Default::default(),
            git_bookmark_pending: None,
            viewer: None,
            picture: None,
            status: None,
            operations: Vec::new(),
            reported_ops: Default::default(),
            last_summary: None,
            clipboard: None,
            safe_mode: false,
            renderer: None,
            mounts: Vec::new(),
            keymap: crate::keymap::Keymap::default(),
            apply_to_rest: false,
            answered: None,
            cancelling: Vec::new(),
            quit_requested: false,
            web: None,
            measurements: Vec::new(),
            terminal: false,
            shell_handoff: false,
            terminal_helper: None,
            term: Default::default(),
            line: Default::default(),
            scroll_to_cursor: true,
            show_keys: false,
            help_filter: String::new(),
            help_step: 0,
            split: Default::default(),
            multi_rename: None,
            time_zone: filecraft_platform::local_time_zone(),
            policy_rows: None,
            review: None,
            review_wait: None,
            review_poll: None,
            review_opening: None,
            review_exit: false,
            quick_view: false,
            previews: true,
            grid_columns: [1, 1],
            pictures: Default::default(),
            preview: None,
            theme_before: None,
            toolbar: Vec::new(),
            colors: Value::Null,
            sizes: (30.0, 22.0, 128.0),
        };
        fe.sync_settings();
        fe.sync_view();
        fe
    }

    fn sync_settings(&mut self) {
        self.colors = self.engine.setting("view.colors").unwrap_or(Value::Null);
        let size = |key: &str, default: f32| self.engine.setting(key).and_then(|v| v.as_u64()).map_or(default, |n| n as f32);
        self.sizes = (size("view.row_height", 30.0), size("view.icon_size", 22.0), size("view.thumbnail_size", 128.0));
        self.read_toolbar();
        self.sync_split();
        self.sync_terminal();
        self.sync_command_line();
        self.keymap = crate::keymap::Keymap::read(&self.engine.setting("keymap").unwrap_or_default());
    }

    /// The panels' view modes are the engine's (per tab); this copy is what the frontends draw.
    pub(crate) fn sync_view(&mut self) {
        for side in 0..2 {
            self.view_mode[side] = self.tab(side).mode;
        }
    }

    pub fn set_view_mode(&mut self, side: usize, mode: ViewMode) {
        self.run("view.mode_set", json!({"target": target(side), "mode": mode.as_str()}));
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    /// The columns a panel shows in its mode: Full always the whole set, Custom the tab's
    /// visible ones in its order, Brief and File List the names (FC-VIEW-01/02).
    pub fn columns(&self, side: usize) -> Vec<filecraft_engine::Column> {
        match self.view_mode[side] {
            ViewMode::Full => filecraft_engine::default_columns(),
            ViewMode::Custom => self.tab(side).columns.iter().filter(|c| c.visible).cloned().collect(),
            ViewMode::Brief | ViewMode::List | ViewMode::Tree | ViewMode::Thumbnails => {
                filecraft_engine::default_columns().into_iter().take(1).collect()
            }
        }
    }

    /// Shows or hides one column of the active tab's custom set (the name never hides).
    pub fn toggle_column(&mut self, key: &str) {
        let side = self.active();
        let mut columns = self.tab(side).columns.clone();
        for c in &mut columns {
            if c.key == key {
                c.visible = !c.visible;
            }
        }
        self.apply_columns(side, &columns);
    }

    /// The colour of `e`'s row when colouring by type is on: a token name or `#rrggbb`.
    pub fn row_color(&self, e: &Entry) -> Option<String> {
        if self.colors["enabled"] != true || is_parent_row(&e.name) {
            return None;
        }
        color_of(&self.colors["rules"], e)
    }

    /// Row height, icon size and thumbnail size in logical pixels (FC-VIEW-02).
    pub fn density(&self) -> (f32, f32, f32) {
        self.sizes
    }

    /// One step taller or shorter rows, larger or smaller icons; silently stops at the limits.
    fn resize_view(&mut self, row: f32, icon: f32) {
        let (h, i, _) = self.sizes;
        let row_height = (h + row).clamp(18.0, 96.0) as u64;
        let icon_size = (i + icon).clamp(12.0, 64.0) as u64;
        self.run("view.density_set", json!({"row_height": row_height, "icon_size": icon_size}));
    }

    /// What a panel's filter lets through, for its header; `None` without a filter.
    pub fn filter_label(&self, side: usize) -> Option<String> {
        let f = &self.tab(side).filter;
        if !f.is_active() {
            return None;
        }
        let mut parts = Vec::new();
        if !f.masks.is_empty() {
            parts.push(f.masks.join(";"));
        }
        if !f.extensions.is_empty() {
            parts.push(f.extensions.iter().map(|x| format!("*.{x}")).collect::<Vec<_>>().join(";"));
        }
        if f.kind.is_some() {
            parts.push(kind_label(f.kind).to_owned());
        }
        Some(format!("Filter: {}", parts.join(", ")))
    }

    fn start_filter(&mut self) {
        let f = &self.tab(self.active()).filter;
        let mask = if f.masks.is_empty() { f.extensions.iter().map(|x| format!("*.{x}")).collect::<Vec<_>>().join(";") } else { f.masks.join(";") };
        self.dialog = Some(Dialog::Filter { mask, kind: f.kind });
    }

    /// Keys of the column dialog; `true` when one was used.
    fn column_keys(&mut self, input: &mut dyn Input) -> bool {
        let Some(Dialog::Columns { columns, cursor }) = self.dialog.as_mut() else { return false };
        let last = columns.len().saturating_sub(1);
        // Shift first: an unshifted pattern also takes the shifted key.
        if input.consume(Mods::SHIFT, Key::Up) {
            if *cursor > 0 {
                columns.swap(*cursor, *cursor - 1);
                *cursor -= 1;
            }
        } else if input.consume(Mods::SHIFT, Key::Down) {
            if *cursor < last {
                columns.swap(*cursor, *cursor + 1);
                *cursor += 1;
            }
        } else if input.consume(Mods::NONE, Key::Up) {
            *cursor = cursor.saturating_sub(1);
        } else if input.consume(Mods::NONE, Key::Down) {
            *cursor = (*cursor + 1).min(last);
        } else if input.consume(Mods::NONE, Key::Space) {
            if let Some(c) = columns.get_mut(*cursor)
                && c.key != "name"
            {
                c.visible = !c.visible;
            }
        } else if input.consume(Mods::NONE, Key::Left) {
            if let Some(c) = columns.get_mut(*cursor) {
                c.width = c.width.saturating_sub(10).max(*COLUMN_WIDTH.start());
            }
        } else if input.consume(Mods::NONE, Key::Right) {
            if let Some(c) = columns.get_mut(*cursor) {
                c.width = (c.width + 10).min(*COLUMN_WIDTH.end());
            }
        } else {
            return false;
        }
        input.discard_text();
        true
    }

    /// Makes `columns` the panel's Custom Columns and what new tabs start with.
    fn apply_columns(&mut self, side: usize, columns: &[Column]) {
        let list: Vec<Value> = columns.iter().map(|c| json!({"key": c.key, "visible": c.visible, "width": c.width})).collect();
        self.run("view.columns_set", json!({"target": target(side), "columns": list}));
        self.run("settings.set", json!({"key": "view.columns", "value": list}));
    }

    pub fn set_time_zone(&mut self, tz: TimeZone) {
        self.time_zone = tz;
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    /// Opens both panels (left, right) at the given directories.
    pub fn open(&mut self, left: &Path, right: &Path) {
        for (i, dir) in [left, right].into_iter().enumerate() {
            let loc = Location::Local(filecraft_platform::path_to_raw(dir));
            self.run("nav.goto", json!({"target": target(i), "location": loc.to_json()}));
        }
    }

    /// Opens both panels (left, right) at the given locations (a sandbox session).
    pub fn open_locations(&mut self, left: &Location, right: &Location) {
        for (i, loc) in [left, right].into_iter().enumerate() {
            self.run("nav.goto", json!({"target": target(i), "location": loc.to_json()}));
        }
    }

    /// One command, as a CLI or MCP client would send it.
    pub fn cmd(&mut self, command: &str, params: Value) -> Result<Value, FcError> {
        let env = CommandEnvelope { request_id: format!("gui{}", self.next_request), command: command.to_owned(), params };
        self.next_request += 1;
        let result = match self.engine.execute(&env) {
            ResponseEnvelope::Ok { data, .. } => Ok(data),
            ResponseEnvelope::Accepted { operation_id, .. } => Ok(json!({"operation_id": operation_id})),
            ResponseEnvelope::Error { error, .. } => Err(error),
        };
        let result = result.and_then(|data| self.ui_requested().map(|()| data));
        if command.starts_with("settings.") || command.starts_with("view.") || command.starts_with("toolbar.") || command.starts_with("keymap.") {
            self.sync_settings();
        }
        self.sync_view();
        result
    }

    /// Runs a command; an error goes to the status line.
    pub fn run(&mut self, command: &str, params: Value) {
        let r = self.cmd(command, params);
        self.report(r);
    }

    pub fn report(&mut self, r: Result<Value, FcError>) {
        if let Err(e) = r {
            self.status = Some(e.message);
        }
    }

    /// Applies background results. Returns true when anything changed (the host redraws).
    pub fn pump(&mut self) -> bool {
        let events = self.engine.pump();
        self.sync_view();
        self.git_sync();
        for ev in &events {
            if ev["event"] == "notice"
                && let Some(m) = ev["message"].as_str()
            {
                self.status = Some(m.to_owned());
            }
            // D-46: a listing is complete, or the order of a large one arrived: the cursor's row may
            // be somewhere else now. (The event, not "was it pending at the last pump": a fast
            // listing is there before the first one.)
            let arrived = ev["event"] == "view" || ev["event"] == "listing" && ev["complete"] == true;
            let session = self.engine.session();
            if arrived && ev["panel"] == session.active.as_str() && ev["tab"] == session.panels[session.active.index()].active_tab {
                self.scroll_to_cursor = true;
            }
        }
        let ops = self.cmd("operation.list", json!({})).ok().and_then(|v| v["operations"].as_array().cloned()).unwrap_or_default();
        let ops_changed = ops != self.operations;
        // D-43: an operation that just finished leaves the strip and says how it ended.
        for op in &ops {
            let id = op["id"].as_u64().unwrap_or(0);
            if finished(op["state"].as_str()) && !self.reported_ops.contains(&id) {
                self.reported_ops.insert(id);
                // A plain "done" does not cover a message set meanwhile (F4 in an archive says how
                // to edit the copy); problems always show.
                let summary = Self::finished_summary(op);
                let plain = op["state"] == "completed" && summary.ends_with(" done");
                if !plain || self.status.is_none() || self.status == self.last_summary {
                    self.status = Some(summary.clone());
                    self.last_summary = Some(summary);
                }
                // Never over something the person is in the middle of; the status line says it then.
                if self.dialog.is_none() && self.viewer.is_none() && !self.terminal_focused() {
                    self.dialog = Self::full_disk_question(op);
                }
            }
        }
        self.operations = ops;
        let viewer_changed = self.poll_viewer();
        for side in 0..2 {
            let tab = self.tab(side);
            // D-43: an empty directory still has its ".." row; the cursor stands on it.
            if tab.cursor.is_none() && tab.pending.is_none() && !tab.sorting() && !tab.rows(self.engine.parent_row()).is_empty() {
                self.run("cursor.move", json!({"target": target(side), "to": "first"}));
            }
        }
        let previews_changed = self.poll_preview() | self.pictures.poll() | self.poll_review() | self.poll_measurements();
        let terminal_changed = self.pump_terminal();
        self.pump_command_line();
        terminal_changed || !events.is_empty() || ops_changed || viewer_changed || previews_changed
    }

    /// Per-frame upkeep that does not depend on drawing: the Multi-Rename preview follows the
    /// panel, the policy detail is dropped once closed. Every frontend calls it once per frame.
    pub fn tick(&mut self) {
        // The names on disk change after Start/Undo; the preview follows the panel's listing.
        if self.multi_rename.is_some() && self.operations.iter().all(|o| finished(o["state"].as_str())) {
            self.refresh_rename_preview();
        }
        if self.dialog != Some(Dialog::AccessPolicy) {
            self.policy_rows = None;
        }
        self.review_tick();
        self.preview_tick();
        for side in 0..2 {
            if self.view_mode[side] == ViewMode::Tree {
                self.tree_load(side);
            }
        }
    }

    /// True while something runs in the background (copy, sorting, viewer load, pictures).
    pub fn busy(&self) -> bool {
        self.operations.iter().any(|o| !finished(o["state"].as_str()))
            || self.engine.operations_settling()
            || (0..2).any(|side| self.tab(side).sorting())
            || self.terminal_busy()
            || self.command_line_busy()
            || self.viewer.as_ref().is_some_and(Viewer::loading)
            || self.picture.as_ref().is_some_and(crate::picture::PictureView::loading)
            || self.preview_loading()
            || self.pictures.busy()
            || self.review().is_some_and(crate::review::Review::loading)
            || self.review_opening()
    }

    pub fn active(&self) -> usize {
        self.engine.session().active.index()
    }

    pub fn tab(&self, side: usize) -> &Tab {
        let p = &self.engine.session().panels[side];
        &p.tabs[p.active_tab]
    }

    pub fn cursor_entry(&self) -> Option<Entry> {
        let tab = self.tab(self.active());
        let c = tab.cursor.as_ref()?;
        if is_parent_row(c) {
            return tab.rows(self.engine.parent_row()).get(0).filter(|e| is_parent_row(&e.name)).cloned();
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

    // --- input ---------------------------------------------------------------------------

    /// One frame of keyboard input. The modal state decides who owns the keyboard: viewer, key
    /// help, Multi-Rename, hotlist, dialog, collision, quick search, then the panel [`KEYMAP`].
    /// Keys a mode does not handle stay in `input` (text fields of the frontend get them).
    pub fn handle_input(&mut self, input: &mut dyn Input) {
        const N: Mods = Mods::NONE;
        if self.picture.is_some() {
            if input.consume(N, Key::Escape) || input.consume(N, Key::F(3)) || input.consume(N, Key::F(10)) {
                self.picture = None;
            } else if input.consume(N, Key::F(4)) {
                self.picture = None;
                self.open_text_viewer();
            }
            input.discard_text();
            return;
        }
        if let Some(v) = self.viewer.as_mut() {
            if input.consume(N, Key::Escape) || input.consume(N, Key::F(3)) || input.consume(N, Key::F(10)) {
                self.viewer = None;
            } else if input.consume(N, Key::Down) {
                v.down(1);
            } else if input.consume(N, Key::Up) {
                v.up(1);
            } else if input.consume(N, Key::PageDown) || input.consume(N, Key::Space) {
                v.down(v.page());
            } else if input.consume(N, Key::PageUp) {
                v.up(v.page());
            } else if input.consume(N, Key::Home) {
                v.home();
            } else if input.consume(N, Key::End) {
                v.end();
            } else if input.consume(N, Key::F(4)) {
                v.toggle_hex();
            } else if input.consume(N, Key::F(2)) {
                v.toggle_wrap();
            } else if input.consume(N, Key::Right) {
                v.scroll_x(8);
            } else if input.consume(N, Key::Left) {
                v.scroll_x(-8);
            }
            input.discard_text();
            return;
        }
        if self.show_keys {
            return self.help_keys(input);
        }
        if self.multi_rename.is_some() {
            if input.consume(N, Key::Escape) {
                self.multi_rename = None;
            }
            return;
        }
        if matches!(self.dialog, Some(Dialog::Drives { .. })) {
            self.drive_keys(input);
            return;
        }
        if matches!(self.dialog, Some(Dialog::GitMounts { .. })) {
            self.git_mounts_keys(input);
            return;
        }
        if matches!(self.dialog, Some(Dialog::GitCommits { .. })) {
            self.git_commits_keys(input);
            self.git_commits_clamp();
            return;
        }
        if self.dialog == Some(Dialog::Hotlist) {
            self.hotlist_keys(input);
            input.discard_text();
            return;
        }
        if let Some(Dialog::SelectMask { dirs, .. }) = self.dialog.as_mut()
            && input.consume(N, Key::F(2))
        {
            *dirs = !*dirs;
            return;
        }
        if matches!(self.dialog, Some(Dialog::GitMount { .. }))
            && (input.consume(N, Key::Tab) || input.consume(N, Key::Up) || input.consume(N, Key::Down))
            && let Some(Dialog::GitMount { on_ca, .. }) = self.dialog.as_mut()
        {
            *on_ca = !*on_ca;
            return;
        }
        if matches!(self.dialog, Some(Dialog::BookmarkAdd { .. }))
            && (input.consume(N, Key::Tab) || input.consume(N, Key::Up) || input.consume(N, Key::Down))
            && let Some(Dialog::BookmarkAdd { on_url, .. }) = self.dialog.as_mut()
        {
            *on_url = !*on_url;
            return;
        }
        if self.key_editor_keys(input)
            || self.settings_keys(input)
            || self.web_keys(input)
            || self.full_disk_keys(input)
            || self.column_keys(input)
            || self.theme_keys(input)
            || self.ux_keys(input)
        {
            return;
        }
        if let Some(Dialog::Filter { kind, .. }) = self.dialog.as_mut() {
            const KINDS: [Option<FilterKind>; 4] = [None, Some(FilterKind::File), Some(FilterKind::Dir), Some(FilterKind::Link)];
            let at = KINDS.iter().position(|k| k == kind).unwrap_or(0);
            if input.consume(N, Key::Up) {
                *kind = KINDS[(at + KINDS.len() - 1) % KINDS.len()];
                return;
            }
            if input.consume(N, Key::Down) {
                *kind = KINDS[(at + 1) % KINDS.len()];
                return;
            }
        }
        if matches!(self.dialog, Some(Dialog::GoTo { .. })) {
            // Up/Down walk the panel's history into the path field.
            let up = input.consume(N, Key::Up);
            let down = !up && input.consume(N, Key::Down);
            if up || down {
                let history = self.history(self.active());
                if let Some(Dialog::GoTo { path, pick }) = self.dialog.as_mut() {
                    let next = match (*pick, down) {
                        (None, true) if !history.is_empty() => Some(0),
                        (Some(i), true) => Some((i + 1).min(history.len() - 1)),
                        (Some(i), false) if i > 0 => Some(i - 1),
                        _ => None,
                    };
                    if let Some(i) = next {
                        path.clone_from(&history[i]);
                    }
                    *pick = next;
                }
                return;
            }
        }
        if self.dialog.is_some() {
            if input.consume(N, Key::Escape) {
                self.close_dialog();
            } else if input.consume(N, Key::Enter) {
                self.confirm_dialog();
            }
            return;
        }
        if let Some(op) = self.pending_decision() {
            // The operation keys work here too (the GUI's operation strip stays clickable).
            for (mods, key, action) in
                [(Mods::CTRL, 'p', Action::OpPause), (Mods::CTRL_SHIFT, 'b', Action::OpBackground), (Mods::CTRL, 'k', Action::OpCancel)]
            {
                if input.consume(mods, Key::Char(key)) {
                    self.act(action);
                    input.discard_text();
                    return;
                }
            }
            // The collision dialog owns the keyboard: 1-9 pick an option, A toggles "apply to all".
            if input.consume(N, Key::Char('a')) {
                self.apply_to_rest = !self.apply_to_rest;
            }
            if let Some(i) = (1..=9).position(|d| input.consume(N, Key::Char(char::from(b'0' + d))))
                && let Some(option) = op["decision"]["options"].get(i).and_then(|o| o["id"].as_str())
            {
                let option = option.to_owned();
                self.resolve(&op, &option);
            }
            input.discard_text();
            return;
        }
        if let Some(q) = self.quick.as_mut() {
            if input.consume(N, Key::Escape) || input.consume(N, Key::Enter) {
                self.quick = None;
                return;
            }
            if input.consume(N, Key::Backspace) {
                q.pop();
                let q = q.clone();
                self.quick_jump(&q);
                return;
            }
        }
        // D-48: what is typed goes to the command line; Ctrl+S searches.
        if self.quick.is_none() && self.command_line_keys(input) {
            return;
        }
        // Without a command line (and after Ctrl+S) it starts or extends the quick search.
        let searching = self.quick.is_some();
        let typed = input.take_text(&mut |t| searching || !t.starts_with([' ', '+', '-', '*']));
        if !typed.is_empty() {
            let q = self.quick.get_or_insert_with(String::new);
            q.push_str(&typed);
            let q = q.clone();
            self.quick_jump(&q);
            return;
        }
        if self.review.is_some()
            && let Some(action) = self.keymap.review().iter().find(|b| input.consume(b.mods, b.key)).map(|b| b.action)
        {
            return self.act(action);
        }
        if let Some(action) = self.keymap.panels().iter().find(|b| input.consume(b.mods, b.key)).map(|b| b.action) {
            self.act(action);
        }
    }

    /// Moves the cursor to the first visible entry starting with `q` (case-insensitive).
    pub(crate) fn quick_jump(&mut self, q: &str) {
        let side = self.active();
        let needle = q.to_lowercase();
        let rows = self.tab(side).rows(false);
        let hit = rows.iter().find(|e| e.name.display_lossy().to_lowercase().starts_with(&needle)).map(|e| e.name.clone());
        if let Some(name) = hit {
            self.set_cursor(side, &name);
            self.scroll_to_cursor = true;
        }
    }

    // --- actions (each is one engine command; keys, menus and buttons share them) ---------

    /// Carries out one action for the active panel.
    pub fn act(&mut self, action: Action) {
        // A review only looks (FC-SBCR-01/05): what changes files, opens an editor or a program
        // does not even start a dialog. The engine refuses the commands too (`review_gate`).
        if self.review.is_some() && review_blocks(action) {
            self.status = Some("A review only looks; Validate, Commit or Discard the whole sandbox".into());
            return;
        }
        let side = self.active();
        if self.view_mode[side] == ViewMode::Tree && self.tree_act(side, action) {
            return;
        }
        // In the thumbnail grid Up and Down move by a row, Left and Right by one (FC-VIEW-01).
        if self.view_mode[side] == ViewMode::Thumbnails {
            let row = i64::try_from(self.grid_columns[side].max(1)).unwrap_or(1);
            let page = (PAGE / row).max(1) * row;
            let by = match action {
                Action::CursorUp => Some(-row),
                Action::CursorDown => Some(row),
                Action::PageUp => Some(-page),
                Action::PageDown => Some(page),
                Action::TreeCollapse => Some(-1),
                Action::TreeExpand => Some(1),
                _ => None,
            };
            if let Some(by) = by {
                return self.move_cursor(by);
            }
        }
        let t = target(side);
        match action {
            Action::CursorUp => self.move_cursor(-1),
            Action::CursorDown => self.move_cursor(1),
            Action::PageUp => self.move_cursor(-PAGE),
            Action::PageDown => self.move_cursor(PAGE),
            Action::CursorFirst => self.cursor_to("first"),
            Action::CursorLast => self.cursor_to("last"),
            Action::Enter => self.enter(),
            Action::Parent => {
                self.run("nav.parent", json!({"target": t}));
                self.scroll_to_cursor = true;
            }
            Action::Back => self.run("nav.back", json!({"target": t})),
            Action::Forward => self.run("nav.forward", json!({"target": t})),
            Action::Refresh => {
                self.measurements.clear();
                // On a Git panel Ctrl+R fetches (SPEC §17.4); the listing is redone either way.
                if let Some(mount) = self.git_mount_of(side) {
                    self.git_fetch(&mount);
                }
                self.run("nav.refresh", json!({"target": t}));
                self.tree_forget(side);
            }
            Action::Home => {
                // In a restricted session "home" is the virtual root (the real home lies outside).
                let home = if self.engine.access_policy().is_some() {
                    self.engine.user_location("/").ok()
                } else {
                    std::env::var_os("HOME").map(|h| Location::Local(filecraft_platform::path_to_raw(Path::new(&h))))
                };
                if let Some(loc) = home {
                    self.run("nav.goto", json!({"target": t, "location": loc.to_json()}));
                }
                self.scroll_to_cursor = true;
            }
            Action::OtherPanel => self.focus(1 - side),
            Action::SplitLeft => self.split_step(false),
            Action::SplitRight => self.split_step(true),
            Action::SplitEqual => self.split_equal(),
            Action::OnePanel if self.terminal_focused() => self.toggle_terminal_full(),
            Action::OnePanel => self.toggle_one_panel(),
            Action::Terminal => self.toggle_terminal(),
            Action::TerminalShow => self.show_terminal(),
            Action::QuickSearch => {
                self.terminal_focus(false);
                self.quick = Some(String::new());
            }
            Action::InsertName => self.command_line_insert(false),
            Action::InsertPath => self.command_line_insert(true),
            Action::HistoryBack => self.command_line_history(true),
            Action::HistoryForward => self.command_line_history(false),
            Action::TerminalTaller => self.terminal_resize_step(true),
            Action::TerminalShorter => self.terminal_resize_step(false),
            Action::MirrorPanel => self.mirror_panel(side),
            Action::OpenInOther => self.open_in_other(side),
            Action::SwapPanels => {
                self.run("panel.swap", json!({}));
                self.tree.swap(0, 1);
            }
            Action::SelectAdvance => self.toggle_selection_at_cursor(true),
            Action::SelectToggle => self.toggle_selection_at_cursor(false),
            Action::MeasureSize => self.measure_at_cursor(),
            Action::SelectAll => self.run("selection.all", json!({"target": t})),
            Action::SelectNone => self.run("selection.clear", json!({"target": t})),
            Action::SelectMask => self.dialog = Some(Dialog::SelectMask { mask: String::new(), select: true, dirs: false }),
            Action::UnselectMask => self.dialog = Some(Dialog::SelectMask { mask: String::new(), select: false, dirs: false }),
            Action::SelectInvert => self.run("selection.invert", json!({"target": t})),
            Action::TabNew => {
                let mut p = json!({"target": t});
                if let Some(l) = self.tab(side).location.as_ref().map(Location::to_json) {
                    p["location"] = l;
                }
                self.run("tab.open", p);
            }
            Action::TabClose => {
                if self.engine.session().panels[side].tabs.len() > 1 {
                    let index = self.engine.session().panels[side].active_tab;
                    self.run("tab.close", json!({"target": t, "index": index}));
                }
            }
            Action::TabNext | Action::TabPrev => {
                let p = &self.engine.session().panels[side];
                let n = p.tabs.len();
                let next = if action == Action::TabPrev { (p.active_tab + n - 1) % n } else { (p.active_tab + 1) % n };
                self.run("tab.activate", json!({"target": t, "index": next}));
            }
            Action::ToggleHidden => {
                let show = !self.tab(side).show_hidden;
                self.run("view.hidden_set", json!({"target": t, "show": show}));
                // D-41: the choice is remembered for new tabs and the next start.
                self.run("settings.set", json!({"key": "view.show_hidden", "value": show}));
            }
            Action::ViewBrief => self.set_view_mode(side, ViewMode::Brief),
            Action::ViewFull => self.set_view_mode(side, ViewMode::Full),
            Action::ViewList => self.set_view_mode(side, ViewMode::List),
            Action::ViewCustom => self.set_view_mode(side, ViewMode::Custom),
            Action::ViewTree => self.tree_start(side),
            Action::TreeExpand | Action::TreeCollapse => {}
            Action::ViewThumbnails => self.set_view_mode(side, ViewMode::Thumbnails),
            Action::QuickView => self.toggle_quick_view(),
            Action::Filter => self.start_filter(),
            Action::Columns => self.dialog = Some(Dialog::Columns { columns: self.tab(side).columns.clone(), cursor: 0 }),
            Action::Colors => {
                let on = self.colors["enabled"] == true;
                self.run("view.colors_set", json!({"enabled": !on}));
            }
            Action::RowsTaller => self.resize_view(4.0, 0.0),
            Action::RowsShorter => self.resize_view(-4.0, 0.0),
            Action::IconsLarger => self.resize_view(0.0, 4.0),
            Action::IconsSmaller => self.resize_view(0.0, -4.0),
            Action::ColumnExtension => self.toggle_column("extension"),
            Action::ColumnSize => self.toggle_column("size"),
            Action::ColumnDate => self.toggle_column("modified"),
            Action::ColumnPermissions => self.toggle_column("permissions"),
            Action::SortName => self.sort_by("name"),
            Action::SortExtension => self.sort_by("extension"),
            Action::SortDate => self.sort_by("modified"),
            Action::SortSize => self.sort_by("size"),
            Action::SortPermissions => self.sort_by("permissions"),
            Action::TabLeft | Action::TabRight => {
                let panel = &self.engine.session().panels[side];
                let (at, n) = (panel.active_tab, panel.tabs.len());
                let to = if action == Action::TabLeft { (at + n - 1) % n } else { (at + 1) % n };
                self.run("tab.reorder", json!({"target": t, "index": at, "to": to}));
            }
            Action::SyncPanels => {
                let on = self.engine.sync_state().is_none();
                self.run("panel.sync_set", json!({"enabled": on}));
            }
            Action::CopyName => self.run("clipboard.copy_name", json!({"target": t})),
            Action::CopyPath => self.run("clipboard.copy_path", json!({"target": t})),
            Action::View => self.open_viewer(),
            Action::Copy => self.start_transfer(false),
            Action::Move => self.start_transfer(true),
            Action::Rename => self.start_rename(),
            Action::Mkdir => self.dialog = Some(Dialog::Mkdir { name: String::new() }),
            Action::Trash => self.start_remove(false),
            Action::Delete => self.start_remove(true),
            Action::Pack => self.start_pack(),
            Action::Unpack => self.start_unpack(),
            Action::MultiRename => self.start_multi_rename(),
            Action::Hotlist => {
                self.hotlist = Hotlist::default();
                self.dialog = Some(Dialog::Hotlist);
            }
            Action::Shell => {
                // D-39: the TUI runs the shell itself (and skips the "press Enter" pause after it).
                match self.cmd("shell.open", json!({"target": t, "terminal": self.terminal})) {
                    Ok(v) => self.shell_handoff = v["opened"] == "run_here",
                    Err(e) => self.status = Some(e.message),
                }
            }
            Action::GitMount => self.git_mount_dialog(),
            Action::WebServer => self.web_toggle(),
            Action::GitCommits => self.git_commits_dialog(),
            Action::GitMounts => self.git_mounts_dialog(),
            Action::DrivesLeft => self.drives_dialog(0),
            Action::DrivesRight => self.drives_dialog(1),
            Action::BookmarkAdd => self.dialog = Some(Dialog::BookmarkAdd { label: String::new(), url: String::new(), on_url: false }),
            Action::Themes => self.open_themes(),
            Action::Toolbar => self.open_toolbar(),
            Action::TerminalSettings => self.terminal_settings_dialog(),
            Action::Associations => self.associations_dialog(),
            Action::Keys => self.keys_dialog(),
            Action::Settings => self.general_settings_dialog(),
            Action::ContextMenu => self.open_context_menu(),
            Action::AccessPolicy => self.open_access_policy(),
            Action::Recover => match self.cmd("operation.recover", json!({})) {
                Ok(v) => self.status = Some(format!("{} journal(s) recovered", v["reports"].as_array().map_or(0, Vec::len))),
                Err(e) => self.status = Some(e.message),
            },
            Action::ZipWrite => {
                if self.engine.zip_write() {
                    self.engine.set_zip_write(false);
                } else {
                    self.dialog = Some(Dialog::ZipWrite);
                }
            }
            Action::KeysHelp => self.open_help(),
            Action::Edit => self.start_edit(),
            Action::OpenWith => {
                if !self.engine.can_launch() {
                    self.status = Some("Opening files with other programs is not available in this session.".into());
                } else if self.cursor_entry().is_some_and(|e| e.kind == EntryKind::File) {
                    self.dialog = Some(Dialog::OpenWith { command: String::new(), always: false });
                }
            }
            Action::GoTo => {
                let path = self.tab(side).location.as_ref().map(|l| self.engine.display_location(l)).unwrap_or_default();
                self.dialog = Some(Dialog::GoTo { path, pick: None });
            }
            Action::OpPause | Action::OpBackground | Action::OpCancel => self.control_operation(action),
            Action::ReviewClose => {
                self.review_close();
                self.quit_requested |= self.review_exit;
            }
            Action::ReviewValidate => self.review_validate(),
            Action::ReviewCommit => self.review_ask(true),
            Action::ReviewDiscard => self.review_ask(false),
            Action::ReviewFilter => self.review_filter_toggle(),
            Action::ReviewJournal => self.review_journal_toggle(),
            Action::Quit => self.quit(),
        }
    }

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

    pub fn toggle_selection_at_cursor(&mut self, advance: bool) {
        if let Some(e) = self.cursor_entry() {
            let p = self.named(&e.name, json!({}));
            self.run("selection.toggle", p);
        }
        if advance {
            self.move_cursor(1);
        }
    }

    /// Alt+I (D-39): the other panel goes to this panel's place, cursor on the same name.
    fn mirror_panel(&mut self, side: usize) {
        let Some(loc) = self.tab(side).location.as_ref().map(Location::to_json) else { return };
        let mut m = Map::new();
        m.insert("target".into(), target(1 - side));
        m.insert("location".into(), loc);
        if let Some(e) = self.cursor_entry() {
            put_raw_field(&mut m, "cursor", &e.name);
        }
        self.run("nav.goto", Value::Object(m));
    }

    /// Alt+O (D-39): a directory or archive under the cursor opens in the other panel; on a
    /// file the other panel shows the same place, as Alt+I.
    fn open_in_other(&mut self, side: usize) {
        match self.cursor_entry() {
            Some(e)
                if is_parent_row(&e.name)
                    || matches!(e.kind, EntryKind::Dir | EntryKind::Symlink)
                    || (e.kind == EntryKind::File && is_archive(&e.name)) =>
            {
                self.run("nav.enter", json!({"target": target(side), "into": target(1 - side)}));
            }
            _ => self.mirror_panel(side),
        }
    }

    pub fn set_cursor(&mut self, side: usize, name: &RawPath) {
        let mut m = Map::new();
        put_raw_field(&mut m, "name", name);
        m.insert("target".into(), target(side));
        self.run("cursor.set", Value::Object(m));
    }

    pub fn focus(&mut self, side: usize) {
        if side != self.active() {
            self.run("panel.focus", json!({"panel": side_name(side)}));
        }
    }

    /// Enter or a double click: open a directory or archive, view a file.
    pub fn enter(&mut self) {
        let t = target(self.active());
        match self.cursor_entry() {
            Some(e) if matches!(e.kind, EntryKind::Dir | EntryKind::Symlink) || (e.kind == EntryKind::File && is_archive(&e.name)) => {
                self.run("nav.enter", json!({"target": t}));
                self.scroll_to_cursor = true;
            }
            // Smart Open (FC-OPEN-01); without the launch capability the internal viewer.
            Some(_) if self.review.is_none() && self.engine.can_launch() => self.open_file(false),
            Some(_) => self.open_viewer(),
            None => {}
        }
    }

    /// F4 (D-29, D-34 c): the external editor; a file in an archive offers a copy instead.
    fn start_edit(&mut self) {
        let Some(e) = self.cursor_entry().filter(|e| e.kind == EntryKind::File) else { return };
        if !self.engine.can_launch() {
            self.status = Some("Editing with an external editor is not available in this session.".into());
        } else if self.in_archive() {
            self.dialog = Some(Dialog::EditCopy { what: e.name.display_lossy() });
        } else {
            let t = target(self.active());
            let r = self.cmd("file.edit", json!({"target": t, "terminal": self.terminal}));
            self.report(r);
        }
    }

    /// `file.open` of the entry under the cursor: a program asks first while
    /// `open.confirm_execute` is on (D-34 a); a terminal frontend runs programs itself.
    pub fn open_file(&mut self, confirmed: bool) {
        let t = target(self.active());
        match self.cmd("file.open", json!({"target": t, "confirmed": confirmed, "terminal": self.terminal})) {
            Ok(v) if v["confirm"].is_object() => {
                let what = v["confirm"]["name"].as_str().unwrap_or("").to_owned();
                self.dialog = Some(Dialog::Execute { what });
            }
            Ok(_) => {}
            Err(e) => self.status = Some(e.message),
        }
    }

    /// Sorts the active panel by `key`; the same key again reverses the order.
    pub fn sort_by(&mut self, key: &str) {
        let side = self.active();
        let cur = self.tab(side).sort;
        let descending = cur.key.as_str() == key && !cur.descending;
        self.run("view.sort_set", json!({"target": target(side), "key": key, "descending": descending}));
    }

    /// Goes to a path typed in a path box or picked from the history (virtual when restricted).
    pub fn goto_typed(&mut self, side: usize, typed: &str) {
        match self.engine.user_location(typed) {
            Ok(loc) => self.run("nav.goto", json!({"target": target(side), "location": loc.to_json()})),
            Err(e) => self.report(Err(e)),
        }
        self.scroll_to_cursor = true;
    }

    /// Re-reads both panels (a command wrote a file one of them may show).
    pub(crate) fn refresh_panels(&mut self) {
        for side in 0..2 {
            self.run("nav.refresh", json!({"target": target(side)}));
        }
    }

    pub(crate) fn other_location(&self) -> Option<Location> {
        self.tab(1 - self.active()).location.clone()
    }

    /// What a dialog acts on: `"name"` or `n items`.
    pub fn selection_label(&self) -> Option<String> {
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

    fn start_rename(&mut self) {
        if let Some(e) = self.cursor_entry().filter(|e| !is_parent_row(&e.name)) {
            self.dialog = Some(Dialog::Rename { name: e.name.display_lossy(), from: e.name });
        }
    }

    /// Opens the access policy detail (restricted sessions only); one snapshot of the engine's
    /// policy, never the launcher's argv.
    pub fn open_access_policy(&mut self) {
        if let Some(p) = self.engine.access_policy() {
            self.policy_rows = Some(AccessRows::from_snapshot(&p.to_json(false)));
            self.dialog = Some(Dialog::AccessPolicy);
        }
    }

    /// The open access policy detail, if any.
    pub fn access_rows(&self) -> Option<&AccessRows> {
        self.policy_rows.as_ref().filter(|_| self.dialog == Some(Dialog::AccessPolicy))
    }

    /// Whether the active panel shows the inside of an archive.
    pub fn in_archive(&self) -> bool {
        matches!(self.tab(self.active()).location, Some(Location::Archive { .. }))
    }

    /// Closes the open dialog without doing anything (Esc, Cancel).
    pub fn close_dialog(&mut self) {
        if matches!(self.dialog, Some(Dialog::Themes { .. } | Dialog::ThemeEdit { .. } | Dialog::ThemeFile { .. })) {
            return self.theme_cancel();
        }
        self.dialog = None;
        self.policy_rows = None;
    }

    /// Confirms the open dialog (Enter or the OK button).
    pub fn confirm_dialog(&mut self) {
        let Some(d) = self.dialog.take() else { return };
        let t = target(self.active());
        if let Dialog::ReviewConfirm { commit, typed } = &d {
            return self.review_confirm(*commit, typed);
        }
        if matches!(d, Dialog::Themes { .. } | Dialog::ThemeEdit { .. } | Dialog::ThemeFile { .. }) {
            return self.theme_confirm(d);
        }
        if let Dialog::Toolbar { items, .. } = &d {
            return self.toolbar_apply(items);
        }
        if let Dialog::GitCommits { .. } = &d {
            self.dialog = Some(d);
            return self.git_commit_open();
        }
        if let Dialog::SelectMask { mask, select, dirs } = &d {
            self.run("selection.mask", json!({"target": t, "mask": mask, "select": select, "dirs": dirs}));
            return;
        }
        if let Dialog::GitMount { ca_file, .. } = &d
            && let Some((side, id)) = self.git_bookmark_pending.take()
        {
            // D-46: the confirmed bookmark, with the CA as the dialog has it now.
            let mut p = json!({"target": target(side), "id": id});
            if !ca_file.trim().is_empty() {
                p["ca_file"] = json!(ca_file.trim());
            }
            match self.cmd("bookmark.open", p) {
                Ok(_) => self.git_sync(),
                Err(e) => {
                    self.status = Some(e.message);
                    self.git_bookmark_pending = Some((side, id));
                    self.dialog = Some(d);
                }
            }
            return;
        }
        if let Dialog::GitMount { url, ca_file, .. } = &d {
            if !self.git_mount_submit(t, url, ca_file) {
                // An error keeps what was typed (status says why).
                self.dialog = Some(d);
            }
            return;
        }
        if let Dialog::Context { cursor, items, .. } = &d {
            // The chosen action, exactly as its key or menu item would run it.
            if let Some((_, action)) = items.get(*cursor) {
                self.act(*action);
            }
            return;
        }
        // The view dialogs change no files: they keep the selection.
        match &d {
            Dialog::Filter { mask, kind } => {
                let mut p = json!({"target": t});
                if !mask.trim().is_empty() {
                    p["mask"] = json!(mask.trim());
                }
                if let Some(k) = kind {
                    p["kind"] = json!(k.as_str());
                }
                return self.run("view.filter_set", p);
            }
            Dialog::Columns { columns, .. } => {
                let side = self.active();
                self.apply_columns(side, columns);
                return self.set_view_mode(side, ViewMode::Custom);
            }
            _ => {}
        }
        let r = match d {
            Dialog::ReviewConfirm { .. } | Dialog::GitMount { .. } | Dialog::SelectMask { .. } => return,
            Dialog::Filter { .. }
            | Dialog::Columns { .. }
            | Dialog::Themes { .. }
            | Dialog::ThemeEdit { .. }
            | Dialog::ThemeFile { .. }
            | Dialog::Toolbar { .. }
            | Dialog::Context { .. } => Ok(json!({})),
            Dialog::Transfer { moving, dest, background } => {
                // The other panel may be inside an archive: its display form is not a path.
                let dest = match self.other_location() {
                    Some(l) if self.engine.display_location(&l) == dest => Ok(l),
                    _ => self.engine.user_location(&dest),
                };
                let mode = if background { "background" } else { "foreground" };
                dest.and_then(|dest| {
                    self.cmd(if moving { "file.move" } else { "file.copy" }, json!({"target": t, "dest": dest.to_json(), "mode": mode}))
                })
            }
            Dialog::Mkdir { name } if !name.is_empty() => self.cmd("file.mkdir", json!({"target": t, "name": name})),
            Dialog::Mkdir { .. } => Ok(json!({})),
            Dialog::Rename { from, name } => {
                // `file.rename` takes `source` and `new_name` only (unknown parameters are refused, D-32 P3).
                let mut m = Map::new();
                m.insert("target".into(), t);
                m.insert("new_name".into(), json!(name));
                // `file.rename` takes `source`: the entry inside the current place, wherever that
                // is (a local directory, a sandbox, an archive: the engine decides what is allowed).
                let here = self.tab(self.active()).location.clone();
                match here.map(|dir| self.engine.child_location(&dir, &from)) {
                    Some(Ok(source)) => {
                        m.insert("source".into(), source.to_json());
                        self.cmd("file.rename", Value::Object(m))
                    }
                    Some(Err(e)) => Err(e),
                    None => Ok(json!({})),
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
                self.cmd("archive.pack", json!({"target": t, "name": name, "format": if zip { "zip" } else { "tar.gz" }}))
            }
            Dialog::Unpack { dest, subdir } => self
                .engine
                .user_location(dest.trim())
                .and_then(|dest| self.cmd("archive.unpack", json!({"target": t, "dest": dest.to_json(), "subdir": subdir}))),
            Dialog::QuitRunning => {
                self.quit_requested = true;
                Ok(json!({}))
            }
            Dialog::Settings { title, rows, .. } => {
                self.settings_save(title, rows);
                Ok(json!({}))
            }
            Dialog::FullDisk { agreed: false, .. } | Dialog::Keys { .. } => Ok(json!({})),
            Dialog::FullDisk { moving, sources, dest, .. } => self.overwrite_in_place(moving, &sources, &dest),
            web @ Dialog::WebServer { .. } => {
                self.web_start(t.clone(), web);
                Ok(json!({}))
            }
            Dialog::WebInfo => Ok(json!({})),
            Dialog::ZipWrite => {
                self.engine.set_zip_write(true);
                Ok(json!({}))
            }
            Dialog::Hotlist | Dialog::AccessPolicy | Dialog::Drives { .. } | Dialog::GitCommits { .. } | Dialog::GitMounts { .. } => Ok(json!({})),
            Dialog::BookmarkAdd { label, url, .. } => self.add_bookmark_named(label.trim(), url.trim()),
            Dialog::EditCopy { what } => {
                // D-34 c: a copy in the other panel, edited there (nothing is written back).
                match self.other_location() {
                    Some(dest) => {
                        let r = self.cmd("file.copy", json!({"target": t, "dest": dest.to_json(), "mode": "foreground"}));
                        if r.is_ok() {
                            self.status = Some(format!("\"{what}\" is copied to the other panel; edit it there with F4."));
                        }
                        r
                    }
                    None => Ok(json!({})),
                }
            }
            Dialog::OpenWith { command, always } => {
                let argv = filecraft_engine::split_command(&command);
                if argv.is_empty() {
                    Ok(json!({}))
                } else {
                    self.cmd("file.open_with", json!({"target": t, "argv": argv, "always": always, "terminal": self.terminal}))
                }
            }
            Dialog::Execute { .. } => {
                self.open_file(true);
                Ok(json!({}))
            }
            Dialog::GoTo { path, .. } => {
                let side = self.active();
                self.goto_typed(side, path.trim());
                Ok(json!({}))
            }
            Dialog::Remove { permanent, .. } => {
                if permanent {
                    self.cmd("file.delete", json!({"target": t, "confirm": true}))
                } else {
                    self.cmd("file.trash", json!({"target": t}))
                }
            }
        };
        self.report(r);
        // Clear the selection after an accepted batch, like TC does.
        let t = target(self.active());
        let _ = self.cmd("selection.clear", json!({"target": t}));
    }

    // --- hotlist -------------------------------------------------------------------------

    pub fn bookmarks(&mut self) -> Vec<Value> {
        self.cmd("bookmark.list", json!({})).ok().and_then(|v| v["bookmarks"].as_array().cloned()).unwrap_or_default()
    }

    /// The rows of the bookmark list: by name, narrowed by the `/` search (D-39).
    pub fn hotlist_rows(&mut self) -> Vec<Value> {
        let all = self.bookmarks();
        match self.hotlist.filter.as_deref().map(str::to_lowercase) {
            Some(f) if !f.is_empty() => all.into_iter().filter(|b| b["label"].as_str().unwrap_or("").to_lowercase().contains(&f)).collect(),
            _ => all,
        }
    }

    /// What Alt+F1 and Alt+F2 offer: the virtual drives, then the mounted disks (FC-UX-02).
    pub fn place_rows(&mut self) -> Vec<Value> {
        let mut rows = self.drive_rows();
        rows.extend(self.mounts.iter().cloned());
        rows
    }

    /// A row of [`Frontend::place_rows`]: the letter (none for a disk), then the text.
    pub fn place_text(&self, row: &Value) -> (String, String) {
        let place = Location::from_json(&row["location"]).map(|l| self.engine.display_location(&l)).unwrap_or_default();
        if let Some(letter) = row["drive"].as_str() {
            let place = if row["git"].is_object() { format!("git  {}", row["git"]["url"].as_str().unwrap_or("")) } else { place };
            return (format!("{letter}:"), format!("{:<20} {place}", row["label"].as_str().unwrap_or("?")));
        }
        let space = match (row["free"].as_u64(), row["total"].as_u64()) {
            (Some(free), Some(total)) => format!("{} free of {}", human_size(free), human_size(total)),
            _ => "network".into(),
        };
        let lock = if row["read_only"] == true { ", read-only" } else { "" };
        (String::new(), format!("{place:<20} {space} ({}{lock})", row["filesystem"].as_str().unwrap_or("?")))
    }

    /// The free space of the disk panel `side` shows, for the status line.
    pub fn space_label(&self, side: usize) -> Option<String> {
        let (free, total) = self.tab(side).space?;
        Some(format!("{} free of {}", human_size(free), human_size(total)))
    }

    /// The mark of synchronous navigation: on, or on but this place has no counterpart.
    pub fn sync_label(&self) -> Option<&'static str> {
        self.engine.sync_state().map(|matched| if matched { "SYNC" } else { "SYNC: no match" })
    }

    /// The virtual drives (D-44): bookmarks with a letter, by letter.
    pub fn drive_rows(&mut self) -> Vec<Value> {
        let mut rows: Vec<Value> = self.bookmarks().into_iter().filter(|b| b["drive"].is_string()).collect();
        rows.sort_by(|a, b| a["drive"].as_str().cmp(&b["drive"].as_str()));
        rows
    }

    /// Alt+F1 / Alt+F2: the drive list for panel `side`, or how to make drives when there are none.
    fn drives_dialog(&mut self, side: usize) {
        self.mounts = self.cmd("nav.mounts", json!({})).ok().and_then(|v| v["mounts"].as_array().cloned()).unwrap_or_default();
        if self.place_rows().is_empty() {
            self.status = Some("No drives yet: in the bookmarks (Ctrl+D) F2 and a letter C to Z makes a bookmark a drive".into());
        } else {
            self.dialog = Some(Dialog::Drives { side, cursor: 0 });
        }
    }

    /// The drive list owns the keyboard (D-44): arrows move, Enter or a drive's letter opens it.
    fn drive_keys(&mut self, input: &mut dyn Input) {
        const N: Mods = Mods::NONE;
        let Some(Dialog::Drives { side, cursor }) = self.dialog else { return };
        let rows = self.place_rows();
        let last = rows.len().saturating_sub(1);
        let to = |c: usize| Some(Dialog::Drives { side, cursor: c });
        if input.consume(N, Key::Escape) {
            self.dialog = None;
        } else if input.consume(N, Key::Up) {
            self.dialog = to(cursor.saturating_sub(1));
        } else if input.consume(N, Key::Down) {
            self.dialog = to((cursor + 1).min(last));
        } else if input.consume(N, Key::Home) || input.consume(N, Key::PageUp) {
            self.dialog = to(0);
        } else if input.consume(N, Key::End) || input.consume(N, Key::PageDown) {
            self.dialog = to(last);
        } else if input.consume(N, Key::Enter) {
            self.open_drive(side, cursor);
        } else {
            let typed = typed_letter(input);
            if let Some(i) = typed.and_then(|c| {
                let c = c.to_ascii_uppercase().to_string();
                rows.iter().position(|b| b["drive"].as_str() == Some(c.as_str()))
            }) {
                self.open_drive(side, i);
            }
        }
        input.discard_text();
    }

    /// Opens row `i` of [`Frontend::place_rows`] in panel `side`, which becomes active.
    pub fn open_drive(&mut self, side: usize, i: usize) {
        let Some(b) = self.place_rows().get(i).cloned() else { return };
        self.dialog = None;
        self.run("panel.focus", json!({"panel": side_name(side)}));
        if b["filesystem"].is_string() {
            return self.run("nav.mount_open", json!({"target": target(side), "location": b["location"]}));
        }
        self.open_bookmark_value(side, &b);
    }

    /// Opens row `i` of [`Frontend::hotlist_rows`].
    pub fn open_bookmark(&mut self, i: usize) {
        if let Some(b) = self.hotlist_rows().get(i).cloned() {
            self.dialog = None;
            self.hotlist = Hotlist::default();
            let side = self.active();
            self.open_bookmark_value(side, &b);
        }
    }

    /// Opens bookmark `b` in panel `side`. D-46: a Git bookmark with a CA file whose address is
    /// not mounted asks first, with Mount Git filled in; Enter there opens the bookmark.
    fn open_bookmark_value(&mut self, side: usize, b: &Value) {
        let Some(id) = b["id"].as_str().map(str::to_owned) else { return };
        if let (Some(url), Some(ca)) = (b["git"]["url"].as_str(), b["git"]["ca_file"].as_str()) {
            let mounted = self
                .cmd("git.mounts", json!({}))
                .ok()
                .is_some_and(|m| m["mounts"].as_array().is_some_and(|a| a.iter().any(|x| x["url"].as_str() == Some(url))));
            if !mounted {
                self.dialog = Some(Dialog::GitMount { url: url.to_owned(), ca_file: ca.to_owned(), on_ca: false });
                self.git_bookmark_pending = Some((side, id));
                return;
            }
        }
        let r = self.cmd("bookmark.open", json!({"target": target(side), "id": id}));
        self.scroll_to_cursor = true;
        self.report(r);
    }

    /// The bookmark list owns the keyboard (D-39). Arrows move, Enter opens, F3 shows the detail;
    /// without a search also D (detail), A or Insert (add the current place), Del (remove),
    /// 1-9 (open) and `/` (search by name; Esc ends it, Backspace edits it).
    fn hotlist_keys(&mut self, input: &mut dyn Input) {
        const N: Mods = Mods::NONE;
        let n = self.hotlist_rows().len();
        let last = n.saturating_sub(1);
        let h = &mut self.hotlist;
        if h.assign {
            // D-44: the next letter C to Z is the row's drive; Delete takes it away; Esc keeps it.
            let i = h.cursor;
            let id = self.hotlist_rows().get(i).and_then(|b| b["id"].as_str().map(str::to_owned));
            if input.consume(N, Key::Escape) {
                self.hotlist.assign = false;
            } else if input.consume(N, Key::Delete) || input.consume(N, Key::Backspace) {
                self.hotlist.assign = false;
                if let Some(id) = id {
                    self.run("bookmark.edit", json!({"id": id, "drive": null}));
                }
            } else {
                let typed = typed_letter(input);
                let letter = typed.map(|c| c.to_ascii_uppercase()).filter(|c| ('C'..='Z').contains(c));
                if let (Some(l), Some(id)) = (letter, id) {
                    self.hotlist.assign = false;
                    self.run("bookmark.edit", json!({"id": id, "drive": l.to_string()}));
                } else if typed.is_some() {
                    self.status = Some("A drive is a letter C to Z".into());
                }
            }
            input.discard_text();
            return;
        }
        if h.detail {
            if input.consume(N, Key::Escape) || input.consume(N, Key::F(3)) || input.consume(N, Key::Char('d')) {
                h.detail = false;
            } else if input.consume(N, Key::Enter) {
                let i = h.cursor;
                self.open_bookmark(i);
            }
            return;
        }
        if input.consume(N, Key::Up) {
            h.cursor = h.cursor.saturating_sub(1);
        } else if input.consume(N, Key::Down) {
            h.cursor = (h.cursor + 1).min(last);
        } else if input.consume(N, Key::Home) || input.consume(N, Key::PageUp) {
            h.cursor = 0;
        } else if input.consume(N, Key::End) || input.consume(N, Key::PageDown) {
            h.cursor = last;
        } else if input.consume(N, Key::Enter) {
            let i = h.cursor;
            self.open_bookmark(i);
            return;
        } else if input.consume(N, Key::F(3)) {
            h.detail = n > 0;
        } else if input.consume(N, Key::F(2)) {
            h.assign = n > 0;
        } else if let Some(f) = h.filter.as_mut() {
            if input.consume(N, Key::Escape) {
                h.filter = None;
            } else if input.consume(N, Key::Backspace) {
                if f.pop().is_none() {
                    h.filter = None;
                }
            } else {
                f.push_str(&input.take_text(&mut |_| true));
            }
            h.cursor = 0;
        } else if input.consume(N, Key::Escape) || input.consume(Mods::CTRL, Key::Char('d')) {
            self.dialog = None;
        } else if input.consume(N, Key::Char('d')) {
            h.detail = n > 0;
        } else if input.consume(N, Key::Delete) {
            let i = h.cursor;
            if let Some(id) = self.hotlist_rows().get(i).and_then(|b| b["id"].as_str().map(str::to_owned)) {
                self.remove_bookmark(&id);
            }
        } else if input.consume(N, Key::Char('a')) || input.consume(N, Key::Insert) {
            self.add_bookmark();
        } else if let Some(i) = (1..=9).position(|d| input.consume(N, Key::Char(char::from(b'0' + d)))) {
            self.open_bookmark(i);
            return;
        } else {
            let typed = input.take_text(&mut |t| t.starts_with('/'));
            if let Some(rest) = typed.strip_prefix('/') {
                h.filter = Some(rest.to_owned());
                h.cursor = 0;
            }
        }
        let n = self.hotlist_rows().len();
        self.hotlist.cursor = self.hotlist.cursor.min(n.saturating_sub(1));
    }

    /// The detail of a bookmark row (D-39): what it is and where it leads, as label/value pairs.
    pub fn bookmark_detail(&mut self, b: &Value) -> Vec<(&'static str, String)> {
        let mut rows = vec![("Name", b["label"].as_str().unwrap_or("").to_owned())];
        if b["git"].is_object() {
            let url = b["git"]["url"].as_str().unwrap_or("").to_owned();
            rows.push(("Kind", "Git repository (read-only)".into()));
            rows.push(("Address", url.clone()));
            rows.push(("Revision", b["git"]["rev"].as_str().unwrap_or("default branch").to_owned()));
            if let Some(ca) = b["git"]["ca_file"].as_str() {
                rows.push(("CA file", ca.to_owned()));
            }
            let mounts = self.cmd("git.mounts", json!({})).unwrap_or_default();
            let state = if mounts["mounts"].as_array().is_some_and(|a| a.iter().any(|m| m["url"] == url.as_str())) {
                "mounted"
            } else if mounts["caches"].as_array().is_some_and(|a| a.iter().any(|m| m["url"] == url.as_str())) {
                "in the cache"
            } else {
                "not downloaded yet"
            };
            rows.push(("State", state.into()));
        } else {
            rows.push(("Kind", "place".into()));
            let shown = Location::from_json(&b["location"]).map(|l| self.engine.display_location(&l)).unwrap_or_default();
            rows.push(("Place", shown));
        }
        rows
    }

    /// Ctrl+B (D-39): a Git bookmark when an address is given, else the active panel's place;
    /// an empty name becomes the repository's or the directory's name.
    fn add_bookmark_named(&mut self, label: &str, url: &str) -> Result<Value, FcError> {
        if !url.is_empty() {
            let fallback = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or(url).trim_end_matches(".git").to_owned();
            let label = if label.is_empty() { fallback.as_str() } else { label };
            return self.cmd("bookmark.add", json!({"label": label, "git": {"url": url}}));
        }
        let Some(loc) = self.tab(self.active()).location.clone() else { return Ok(json!({})) };
        let d = self.engine.display_location(&loc);
        let fallback = d.rsplit(['/', ':']).find(|s| !s.is_empty()).unwrap_or("/").to_owned();
        let label = if label.is_empty() { fallback.as_str() } else { label };
        self.cmd("bookmark.add", json!({"label": label, "location": loc.to_json()}))
    }

    /// Adds the active panel's directory, labelled with its last component.
    pub fn add_bookmark(&mut self) {
        let Some(loc) = self.tab(self.active()).location.clone() else { return };
        let d = self.engine.display_location(&loc);
        let label = d.rsplit(['/', ':']).find(|s| !s.is_empty()).unwrap_or("/").to_owned();
        self.run("bookmark.add", json!({"label": label, "location": loc.to_json()}));
    }

    pub fn remove_bookmark(&mut self, id: &str) {
        self.run("bookmark.remove", json!({"id": id}));
    }

    // --- Multi-Rename --------------------------------------------------------------------

    /// Opens Ctrl+M for the selection (or the entry under the cursor).
    pub fn start_multi_rename(&mut self) {
        let tab = self.tab(self.active());
        let names: Vec<RawPath> = if tab.selection.is_empty() {
            tab.cursor.iter().filter(|c| !is_parent_row(c)).cloned().collect()
        } else {
            tab.selected().into_iter().map(|e| e.name).collect()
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
    pub fn refresh_rename_preview(&mut self) {
        let Some(m) = self.multi_rename.as_ref() else { return };
        let spec = m.spec();
        if m.previewed.as_ref() == Some(&spec) {
            return;
        }
        let names: Vec<Value> = m.names.iter().map(|n| json!(n.display_lossy())).collect();
        let t = target(self.active());
        let r = self.cmd("rename.preview", json!({"target": t, "names": names, "spec": spec}));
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
        let (changes, renamed): (Vec<String>, Vec<RawPath>) = self
            .multi_rename
            .as_ref()
            .map(|m| {
                let changes = m
                    .rows
                    .iter()
                    .filter(|r| r["changed"] == true)
                    .map(|r| format!("{} → {}", r["old"].as_str().unwrap_or(""), r["new"].as_str().unwrap_or("")))
                    .collect();
                let renamed = m
                    .names
                    .iter()
                    .zip(&m.rows)
                    .map(|(n, r)| r["new"].as_str().map_or_else(|| n.clone(), |s| RawPath::from_bytes(s.as_bytes().to_vec())))
                    .collect();
                (changes, renamed)
            })
            .unwrap_or_default();
        let r = self.cmd("rename.apply", json!({"token": token}));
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
        let r = self.cmd("rename.apply", json!({"undo": true}));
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

    // --- viewer --------------------------------------------------------------------------

    pub fn open_viewer(&mut self) {
        self.view_file(self.previews);
    }

    /// F4 in the picture viewer: the file as text or hex.
    fn open_text_viewer(&mut self) {
        self.view_file(false);
    }

    fn view_file(&mut self, pictures: bool) {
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
        // D-42 c: a picture opens the picture viewer, in a terminal too (FC-VIEW-01); F4 there
        // shows its bytes. Where pictures are off it is text or hex as any file.
        let name = e.name.display_lossy();
        if pictures && filecraft_thumbs::is_picture(&name) {
            self.picture = Some(crate::picture::PictureView::new(name, self.engine.window_reader(loc)));
            return;
        }
        // Local files and archive entries alike, by windows read off the UI thread (FC-VWR-01).
        let size = e.size.known().or_else(|| self.engine.size_of(&loc));
        self.viewer = Some(Viewer::new(e.name.display_lossy(), size, self.engine.window_reader(loc)));
    }

    /// Scrolls the viewer by `rows` (the mouse wheel; negative is up).
    pub fn viewer_scroll(&mut self, rows: i64) {
        if let Some(v) = self.viewer.as_mut() {
            let n = usize::try_from(rows.unsigned_abs()).unwrap_or(usize::MAX);
            if rows < 0 { v.up(n) } else { v.down(n) }
        }
    }

    /// Text that should go to the clipboard; the frontend puts it there.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    /// Waits (bounded) until the picture viewer has decoded its picture; for tests.
    pub fn wait_picture(&mut self, timeout: std::time::Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while self.picture.as_ref().is_some_and(crate::picture::PictureView::loading) && std::time::Instant::now() < deadline {
            self.poll_viewer();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Waits (bounded) until the viewer has the window it needs; for tests and a host's first frame.
    pub fn wait_viewer(&mut self, timeout: std::time::Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while self.viewer.as_ref().is_some_and(Viewer::loading) && std::time::Instant::now() < deadline {
            self.poll_viewer();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn poll_viewer(&mut self) -> bool {
        let picture = self.picture.as_mut().is_some_and(crate::picture::PictureView::poll);
        self.viewer.as_mut().is_some_and(Viewer::poll) || picture
    }

    // --- operations and collisions -------------------------------------------------------

    /// The first operation waiting for an answer that has not been given yet.
    pub fn pending_decision(&self) -> Option<Value> {
        self.operations
            .iter()
            .find(|o| {
                let d = &o["decision"];
                let id = o["id"].as_u64().unwrap_or(0);
                !d.is_null() && self.answered != Some((id, d["id"].as_u64().unwrap_or(0))) && !self.cancelling.contains(&id)
            })
            .cloned()
    }

    /// Answers the collision of `op` with `option` (and "apply to all" if it is on).
    pub fn resolve(&mut self, op: &Value, option: &str) {
        let d = &op["decision"];
        self.answered = Some((op["id"].as_u64().unwrap_or(0), d["id"].as_u64().unwrap_or(0)));
        let apply = self.apply_to_rest && d["apply_to_rest"].as_bool().unwrap_or(false);
        self.run("operation.resolve_collision", json!({"id": op["id"], "request_id": d["id"], "option": option, "apply_to_rest": apply}));
        self.apply_to_rest = false;
    }

    /// The operations the strip shows (D-43): the ones not finished; a finished one reports in
    /// the status line once ([`Frontend::pump`]).
    pub fn shown_operations(&self) -> Vec<&Value> {
        self.operations.iter().filter(|o| !finished(o["state"].as_str())).collect()
    }

    /// The status line text of a finished operation.
    fn finished_summary(op: &Value) -> String {
        let kind = match op["kind"].as_str().unwrap_or("operation") {
            "copy" => "Copy",
            "move" => "Move",
            "trash" => "Move to trash",
            "delete" => "Delete",
            "pack" => "Pack",
            "unpack" => "Unpack",
            other => other,
        };
        let r = &op["report"];
        let failed = r["failed"].as_array().or_else(|| r["failures"].as_array()).map_or(0, Vec::len);
        // Why, not only that: the first failure's own words.
        let why = crate::full_disk::first_failure(op).map(|m| format!(": {m}")).unwrap_or_default();
        match op["state"].as_str().unwrap_or("") {
            "completed" if failed == 0 && op["direct"] == true => format!("{kind} done (without guarantees)"),
            "completed" if failed == 0 => format!("{kind} done"),
            "cancelled" => format!("{kind} cancelled"),
            "recovery_required" => format!("{kind} interrupted: Tools → Recover interrupted operations"),
            "failed" => match r["error"]["message"].as_str() {
                Some(m) => format!("{kind} failed: {m}"),
                None => format!("{kind} failed{why}"),
            },
            _ => format!("{kind} done with {failed} failure(s){why}"),
        }
    }

    /// The operation the operation keys act on: the oldest one not finished.
    pub fn current_operation(&self) -> Option<&Value> {
        self.operations.iter().find(|o| !finished(o["state"].as_str()))
    }

    fn control_operation(&mut self, action: Action) {
        let Some(op) = self.current_operation() else {
            self.status = Some("No operation is running.".into());
            return;
        };
        let id = op["id"].clone();
        match action {
            Action::OpPause if op["paused"] == true => self.run("operation.resume", json!({"id": id})),
            Action::OpPause => self.run("operation.pause", json!({"id": id})),
            Action::OpBackground => {
                let mode = if op["mode"] == "background" { "foreground" } else { "background" };
                self.run("operation.set_mode", json!({"id": id, "mode": mode}));
            }
            _ => {
                if let Some(n) = id.as_u64() {
                    self.cancelling.push(n);
                }
                self.run("operation.cancel", json!({"id": id}));
            }
        }
        // Show the new state at once (the next pump confirms it).
        if let Ok(v) = self.cmd("operation.list", json!({})) {
            self.operations = v["operations"].as_array().cloned().unwrap_or_default();
        }
    }

    /// Panel `side`'s history, newest first, without repeats and without where it is now.
    pub fn history(&self, side: usize) -> Vec<String> {
        let tab = self.tab(side);
        let here = tab.location.as_ref().map(|l| self.engine.display_location(l));
        let mut out: Vec<String> = Vec::new();
        for l in tab.history.iter().rev() {
            let d = self.engine.display_location(l);
            if Some(&d) != here.as_ref() && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    /// Pause/Resume, Cancel or Foreground/Background of a running operation.
    pub fn operation_control(&mut self, command: &str, params: Value) {
        self.run(command, params);
    }

    // --- session -------------------------------------------------------------------------

    /// Called once when the frontend closes: the session is saved for the next start.
    pub fn before_exit(&mut self) {
        let _ = self.cmd("session.save", json!({}));
        self.close_terminal();
    }
}

/// Actions that change files, open an editor or run a program: not available in a review.
fn review_blocks(action: Action) -> bool {
    matches!(
        action,
        Action::Copy
            | Action::Move
            | Action::Rename
            | Action::Mkdir
            | Action::Trash
            | Action::Delete
            | Action::Pack
            | Action::Unpack
            | Action::MultiRename
            | Action::Edit
            | Action::OpenWith
            | Action::Recover
            | Action::ZipWrite
            | Action::TabNew
            | Action::TabClose
            | Action::SwapPanels
            | Action::SyncPanels
            | Action::TabLeft
            | Action::TabRight
            | Action::Terminal
            | Action::TerminalShow
            | Action::Shell
    )
}

/// `-rwxr-xr-x`, as `ls -l` writes it (setuid, setgid and sticky as `s`/`S`/`t`/`T`).
pub fn format_mode(mode: u32, dir: bool) -> String {
    let kind = match mode & 0o170_000 {
        0o040_000 => 'd',
        0o120_000 => 'l',
        0o020_000 => 'c',
        0o060_000 => 'b',
        0o010_000 => 'p',
        0o140_000 => 's',
        0 if dir => 'd',
        _ => '-',
    };
    let bit = |m: u32, c: char| if mode & m != 0 { c } else { '-' };
    let special = |exec: u32, set: u32, on: char, off: char| match (mode & exec != 0, mode & set != 0) {
        (true, true) => on,
        (false, true) => off,
        (true, false) => 'x',
        (false, false) => '-',
    };
    let mut s = String::with_capacity(10);
    s.push(kind);
    s.extend([bit(0o400, 'r'), bit(0o200, 'w'), special(0o100, 0o4000, 's', 'S')]);
    s.extend([bit(0o040, 'r'), bit(0o020, 'w'), special(0o010, 0o2000, 's', 'S')]);
    s.extend([bit(0o004, 'r'), bit(0o002, 'w'), special(0o001, 0o1000, 't', 'T')]);
    s
}

/// The text of one cell of an entry's row for a column key (`name` is the caller's: it adds
/// marks and brackets).
pub fn cell(e: &filecraft_model::Entry, key: &str, tz: &TimeZone) -> String {
    let dir = e.kind == EntryKind::Dir;
    match key {
        "extension" if dir => String::new(),
        "extension" => split_ext(&e.name.display_lossy(), e.kind).1.to_owned(),
        "size" if dir => "<DIR>".to_owned(),
        "size" => e.size.known().map(format_size).unwrap_or_default(),
        "modified" => e.modified_ns.known().map(|ns| format_time_in(ns, tz)).unwrap_or_default(),
        "permissions" => e.mode.known().map(|m| format_mode(m, dir)).unwrap_or_default(),
        _ => e.name.display_lossy(),
    }
}
