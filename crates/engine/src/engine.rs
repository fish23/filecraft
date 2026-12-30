//! Command dispatch: parse → catalog → policy → handler (FC-CMD-01, FC-ARC-02). Every adapter
//! (GUI, CLI, MCP, tests) goes through [`Engine::execute`].

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};

use filecraft_model::{CommandEnvelope, EntryKind, ErrorCode, FcError, Limits, Location, Notice, NoticeLevel, RawPath, ResponseEnvelope, raw_field};
use filecraft_platform::{WatchEvent, WatchId, Watcher};
use filecraft_vfs::Vfs;
use serde_json::{Map, Value, json};
use std::io::Read as _;

use crate::access::{Access, AccessPolicy, VirtualPath};
use crate::catalog;
use crate::context::Context;
use crate::listing::{Job, JobResult, ListingService, Waker, WakerSlot};
use crate::queue::{Kind, Lane, Mode, Operations};
use crate::session::{Pending, Session, Side, Tab, is_parent_row};
use crate::sorting::{Sorted, Sorter};
use crate::view::SortKey;
use filecraft_platform::log::Level;

const MAX_PAGE: u64 = 10_000;

/// A Multi-Rename batch: the directory and old → new names.
type RenameBatch = (RenameDir, Vec<(RawPath, RawPath)>);

/// Where a Multi-Rename batch renames: a local directory, or one of the session's sandbox.
#[derive(Clone)]
enum RenameDir {
    Local(std::path::PathBuf),
    Sandbox(filecraft_sandbox::VPath),
}

pub(crate) mod commands;
mod git;
pub(crate) mod keymap;
mod open;
pub(crate) mod review;
pub(crate) mod sandbox;
mod serve;

/// The terminal editor from `$VISUAL`, `$EDITOR`, else the first installed of vim, nano, emacs,
/// vi (D-29, D-42 b); empty when there is none. `exists` tells whether a program is installed.
pub fn default_terminal_editor(visual: Option<&str>, editor: Option<&str>, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    for v in [visual, editor].into_iter().flatten() {
        let argv = split_command(v);
        if !argv.is_empty() {
            return argv;
        }
    }
    ["vim", "nano", "emacs", "vi"].into_iter().find(|n| exists(n)).map(|n| vec![n.to_owned()]).unwrap_or_default()
}

/// An argv as a command line [`split_command`] splits back into the same arguments.
pub fn join_command<S: AsRef<str>>(argv: &[S]) -> String {
    let one = |s: &str| {
        let plain = !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '\\'));
        if plain { s.to_owned() } else { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }
    };
    argv.iter().map(|s| one(s.as_ref())).collect::<Vec<_>>().join(" ")
}

/// A typed command line as an argv: whitespace separates, `'…'`, `"…"` and `\` group, nothing
/// is expanded and nothing runs it through a shell.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => match chars.next() {
                Some(n @ ('"' | '\\')) => cur.push(n),
                Some(n) => {
                    cur.push('\\');
                    cur.push(n);
                }
                None => cur.push('\\'),
            },
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, c) => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

/// Reads a window of a file: (offset, length) → (bytes, end reached). See [`Engine::window_reader`].
pub type WindowReader = Arc<dyn Fn(u64, u64) -> Result<(Vec<u8>, bool), FcError> + Send + Sync>;

pub struct Engine {
    ctx: Context,
    vfs: Arc<Vfs>,
    session: Session,
    /// Builds the orders of large listings off this thread (desktop only).
    sorter: Option<(Sorter, Receiver<Sorted>)>,
    limits: Limits,
    waker: WakerSlot,
    /// Background listing (desktop); `None` = synchronous (CLI, MCP, tests).
    listing: Option<ListingService>,
    watcher: Option<Arc<Watcher>>,
    watch_events: Option<Receiver<WatchEvent>>,
    /// Events produced while handling commands, delivered by the next `pump`.
    queued: Vec<Value>,
    /// Background file operations (desktop, FC-FS-10).
    operations: Operations,
    /// Settings and bookmarks (FC-SET-01/02).
    settings: crate::settings::Settings,
    /// Which theme is shown and the user's themes (FC-THM).
    themes: crate::themes::Themes,
    /// The last Multi-Rename preview: token, directory, old → new for the valid rows.
    rename_plan: Option<(String, RenameBatch)>,
    /// Open streamed writes (`file.write_begin` … `commit`/`abort`): handle → state.
    writes: std::collections::HashMap<String, StreamedWrite>,
    /// Streamed writes into the session's sandbox: the staged data and `expected`.
    sb_writes: std::collections::HashMap<String, (filecraft_sandbox::Staged, Option<Value>, std::time::Instant)>,
    write_idle: std::time::Duration,
    /// Set from another thread: the running command should end.
    cancel: Arc<std::sync::atomic::AtomicBool>,
    /// The last applied batch (directory, old → new), for Undo; filled in by the job.
    last_rename: Arc<std::sync::Mutex<Option<RenameBatch>>>,
    /// How every operation reaches the filesystem when it runs (review P1): the access policy of
    /// a restricted session, else the user's view of the host.
    scope: Arc<dyn filecraft_platform::Scope>,
    /// A program `file.open` left for a terminal frontend to run in the foreground.
    foreground: Option<filecraft_platform::Launch>,
    /// The shell `terminal.open` left for the frontend's built-in terminal (D-48).
    terminal: Option<filecraft_platform::Launch>,
    /// FC-PNL-03: the pair of places whose subdirectories the panels show side by side.
    pub(crate) sync: Option<commands::Sync>,
    /// Viewers without a window (`file.view`), by number.
    viewers: std::collections::BTreeMap<u64, commands::Viewing>,
    /// The keys and actions of the frontend, for `keymap.*`.
    keymap: Option<keymap::KeymapDefaults>,
    /// What UI commands ask of the frontend, which takes it after each command.
    ui_requests: Vec<commands::UiRequest>,
    /// A sandbox the owner only looks at without a review (`sandbox.open`).
    looked_at: Option<filecraft_model::SandboxId>,
    /// The open Change Review (FC.10), with the panels it replaced.
    review: Option<review::State>,
    /// The system git once checked (SPEC §17.4); `None` until the first Git mount.
    git_tool: Option<Arc<filecraft_git::Git>>,
    /// Mounted Git repositories: id → address.
    git_mounts: std::collections::BTreeMap<filecraft_model::GitMountId, String>,
    /// The local web server (D-55), one per session; dropping it stops it.
    web: Option<serve::Web>,
}

/// The frontend of a synchronous run (CLI/MCP): no questions (the policy must decide), no
/// cancellation.
pub(crate) struct NonInteractive;

impl filecraft_ops::OpUi for NonInteractive {
    fn decide(&mut self, req: &filecraft_model::DecisionRequest) -> filecraft_model::DecisionResponse {
        filecraft_model::DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false }
    }
    fn progress(&mut self, _ev: &filecraft_model::ProgressEvent) {}
    fn cancelled(&self) -> bool {
        false
    }
}

fn notice_json(level: NoticeLevel, code: Option<ErrorCode>, message: String) -> Value {
    let mut v = Notice { level, code, message }.to_json();
    v["event"] = json!("notice");
    v
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn obj(params: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    params.as_object().unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn side(name: &str) -> Result<Side, FcError> {
    match name {
        "left" => Ok(Side::Left),
        "right" => Ok(Side::Right),
        _ => Err(invalid(format!("unknown panel {name}"))),
    }
}

fn opt_u64(p: &Map<String, Value>, key: &str) -> Result<Option<u64>, FcError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| invalid(format!("{key} must be a non-negative integer"))),
    }
}

fn opt_bool(p: &Map<String, Value>, key: &str) -> Result<Option<bool>, FcError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| invalid(format!("{key} must be a boolean"))),
    }
}

impl Engine {
    pub fn new(mut ctx: Context) -> Engine {
        let scope: Arc<dyn filecraft_platform::Scope> = match (&ctx.sandbox, &ctx.access) {
            (Some(_), _) => Arc::new(sandbox::NoHost),
            (None, Some(policy)) => Arc::new(crate::access::Scope(policy.clone())),
            (None, None) => Arc::new(filecraft_platform::HostScope),
        };
        let mut vfs = match (&ctx.sandbox, &ctx.access) {
            (Some(sb), _) => Vfs::scoped(Arc::new(filecraft_vfs::NoLocal)).with_sandbox(sb.clone()),
            (None, Some(policy)) => Vfs::scoped(Arc::new(crate::access::Scope(policy.clone()))),
            (None, None) => Vfs::unrestricted(),
        }
        .with_archive_limits(ctx.archive_limits);
        if let Some(d) = &ctx.spool_dir {
            vfs = vfs.with_spool_dir(d.clone());
        }
        let vfs = Arc::new(vfs);
        let waker = WakerSlot::default();
        let (listing, watcher, watch_events) = if ctx.asynchronous {
            let (tx, rx) = channel();
            let w = waker.clone();
            // Without inotify (limits, seccomp) the app still works; refresh stays manual.
            let watcher = Watcher::new(move |ev| {
                let _ = tx.send(ev);
                w.wake();
            })
            .ok()
            .map(Arc::new);
            (Some(ListingService::new(vfs.clone(), waker.clone(), watcher.clone())), watcher, Some(rx))
        } else {
            (None, None, None)
        };
        let sorter = if ctx.asynchronous { Sorter::start(waker.clone()) } else { None };
        let mut operations = Operations::new(waker.clone(), ctx.journal_dir.clone(), vfs.clone());
        operations.scope = scope.clone();
        let (settings, settings_notice) = crate::settings::Settings::load(ctx.config_dir.as_deref());
        if settings.get("archives.zip_write").ok().and_then(|v| v.as_bool()) == Some(true) {
            ctx.zip_write = true;
        }
        if let Some(d) = settings.get("archives.max_depth").ok().and_then(|v| v.as_u64()) {
            vfs.set_max_depth(usize::try_from(d).unwrap_or(5));
        }
        let themes = crate::themes::Themes::new(ctx.config_dir.as_deref());
        let queued = settings_notice.map(|m| notice_json(NoticeLevel::Warning, None, m)).into_iter().collect();
        let mut engine = Engine {
            ctx,
            vfs,
            session: Session::default(),
            sorter,
            limits: Limits::default(),
            waker,
            listing,
            watcher,
            watch_events,
            queued,
            operations,
            settings,
            themes,
            rename_plan: None,
            writes: std::collections::HashMap::new(),
            sb_writes: std::collections::HashMap::new(),
            write_idle: WRITE_IDLE,
            cancel: Arc::default(),
            last_rename: Arc::default(),
            scope,
            foreground: None,
            terminal: None,
            sync: None,
            viewers: std::collections::BTreeMap::new(),
            keymap: None,
            ui_requests: Vec::new(),
            looked_at: None,
            review: None,
            git_tool: None,
            git_mounts: std::collections::BTreeMap::new(),
            web: None,
        };
        for side in 0..2 {
            engine.session.panels[side].tabs = vec![engine.new_tab()];
        }
        engine.apply_log_level();
        engine
    }

    /// The host's wake-up callback (e.g. a winit event-loop proxy): called from worker threads
    /// whenever [`Engine::pump`] has something to deliver. Nothing polls (FC-ECO-01).
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker.set(waker);
    }

    /// A line in the local log. No names, paths or contents (FC-SET-03).
    pub fn log(&self, level: Level, text: impl std::fmt::Display) {
        if let Some(log) = &self.ctx.log {
            log.write(level, text);
        }
    }

    /// Where the log is, while one is kept.
    pub fn log_path(&self) -> Option<&std::path::Path> {
        self.ctx.log.as_ref().map(|l| l.path())
    }

    fn log_operation(&self, ev: &Value) {
        let state = ev["state"].as_str().unwrap_or("");
        if !matches!(state, "completed" | "failed" | "partial" | "cancelled" | "recovery_required") {
            return;
        }
        let r = &ev["report"];
        let mut codes: Vec<&str> = r["failed"].as_array().into_iter().flatten().filter_map(|f| f["error"]["code"].as_str()).collect();
        codes.extend(r["error"]["code"].as_str());
        codes.sort_unstable();
        codes.dedup();
        let failed = r["failed"].as_array().map_or(0, Vec::len);
        let level = if state == "completed" { Level::Info } else { Level::Warn };
        let direct = if ev["direct"] == true { " direct, without guarantees" } else { "" };
        let done = r["copied"].as_u64().or_else(|| r["removed"].as_u64()).unwrap_or(0);
        self.log(
            level,
            format_args!("{} {state}{direct}: {done} done, {failed} failed {}", ev["kind"].as_str().unwrap_or("operation"), codes.join(" ")),
        );
    }

    pub(crate) fn vfs_handle(&self) -> Arc<filecraft_vfs::Vfs> {
        self.vfs.clone()
    }

    /// Wakes the host from a frontend's own worker (pictures), whenever its waker was set.
    pub fn waker_fn(&self) -> Waker {
        let slot = self.waker.clone();
        std::sync::Arc::new(move || slot.wake())
    }

    /// Applies finished background work and returns events for the frontend: `listing`
    /// (progress of a tab's listing) and `notice`. Never blocks.
    pub fn pump(&mut self) -> Vec<Value> {
        let mut events = std::mem::take(&mut self.queued);
        let mut refresh: Vec<u64> = Vec::new();
        if let Some(rx) = &self.watch_events {
            while let Ok(ev) = rx.try_recv() {
                for panel in &self.session.panels {
                    for tab in &panel.tabs {
                        let hit = match ev {
                            WatchEvent::Overflow => tab.location.is_some(),
                            WatchEvent::Changed(id) => tab.watch == Some(id),
                        };
                        if hit && !refresh.contains(&tab.id) {
                            refresh.push(tab.id);
                        }
                    }
                }
            }
        }
        for id in refresh {
            if let Some((side, i)) = self.find_tab(id) {
                let tab = &self.session.panels[side.index()].tabs[i];
                if tab.pending.is_none()
                    && let Some(loc) = tab.location.clone()
                {
                    self.start_listing(side, i, vec![loc], Pending::refresh());
                }
            }
        }
        let results: Vec<JobResult> = match &self.listing {
            Some(l) => l.results.try_iter().collect(),
            None => Vec::new(),
        };
        for r in results {
            self.apply_result(r, &mut events);
        }
        self.take_orders(&mut events);
        let (op_events, finished) = self.operations.events();
        for ev in &op_events {
            self.log_operation(ev);
        }
        events.extend(op_events);
        if finished {
            self.refresh_all();
        }
        self.operations.schedule();
        for ev in &mut events {
            self.outbound(ev);
        }
        events
    }

    /// Takes over the orders of large listings the worker finished and starts those that are due.
    fn take_orders(&self, events: &mut Vec<Value>) {
        let Some((_, results)) = &self.sorter else { return };
        for sorted in results.try_iter() {
            let Some((side, i)) = self.find_tab(sorted.tab_id) else { continue };
            let tab = &self.session.panels[side.index()].tabs[i];
            if tab.take_order(sorted) {
                events.push(json!({"event": "view", "panel": side.as_str(), "tab": i, "generation": tab.generation, "total": tab.view_len()}));
            }
        }
        for panel in &self.session.panels {
            panel.tabs[panel.active_tab].prepare_view();
        }
    }

    fn find_tab(&self, id: u64) -> Option<(Side, usize)> {
        [Side::Left, Side::Right]
            .into_iter()
            .find_map(|side| self.session.panels[side.index()].tabs.iter().position(|t| t.id == id).map(|i| (side, i)))
    }

    /// Starts a background listing for a tab; any listing still running for it is cancelled.
    fn start_listing(&mut self, side: Side, i: usize, candidates: Vec<Location>, mut pending: Pending) -> u64 {
        let tab = &mut self.session.panels[side.index()].tabs[i];
        if let Some(old) = &tab.pending {
            old.cancel.store(true, Ordering::Relaxed);
        }
        tab.sorter = self.sorter.as_ref().map(|(s, _)| s.clone());
        tab.generation += 1;
        pending.generation = tab.generation;
        pending.requested = candidates[0].clone();
        let job = Job { tab_id: tab.id, generation: tab.generation, candidates, cancel: pending.cancel.clone() };
        tab.pending = Some(pending);
        if let Some(l) = &self.listing {
            l.submit(job);
        }
        tab.generation
    }

    fn apply_result(&mut self, r: JobResult, events: &mut Vec<Value>) {
        let (tab_id, generation) = match &r {
            JobResult::Batch { tab_id, generation, .. } | JobResult::Failed { tab_id, generation, .. } => (*tab_id, *generation),
        };
        let watch = match &r {
            JobResult::Batch { watch, .. } => *watch,
            JobResult::Failed { .. } => None,
        };
        let drop_watch = |w: &Option<Arc<Watcher>>| {
            if let (Some(w), Some(id)) = (w, watch) {
                w.unwatch(id);
            }
        };
        let Some((side, i)) = self.find_tab(tab_id) else {
            drop_watch(&self.watcher);
            return;
        };
        let tab = &mut self.session.panels[side.index()].tabs[i];
        if tab.pending.as_ref().is_none_or(|p| p.generation != generation) {
            drop_watch(&self.watcher);
            return; // superseded: late results are dropped (FC-PNL-05)
        }
        match r {
            JobResult::Failed { error, .. } => {
                let Some(pending) = tab.pending.take() else { return };
                if pending.follows {
                    events.push(self.sync_failed(&pending.requested, &error));
                    return;
                }
                events.push(notice_json(NoticeLevel::Error, Some(error.code), error.message.clone()));
                if pending.mirror && matches!(error.code, ErrorCode::NotFound | ErrorCode::NotADirectory) {
                    self.session.panels[side.index()].tabs[i].show_missing(pending.requested.clone());
                } else if pending.keep_state && matches!(error.code, ErrorCode::NotFound | ErrorCode::NotADirectory) {
                    self.relocate(side, i, &pending.requested);
                }
            }
            JobResult::Batch { location, entries, first, last, watch, space, .. } => {
                let Some(pending) = tab.pending.as_mut() else { return };
                if pending.keep_state {
                    pending.buffer.extend(entries);
                } else if first {
                    let record = pending.record;
                    if record {
                        tab.push_history(location.clone());
                    }
                    let generation = tab.generation;
                    tab.set_listing(location.clone(), entries, false);
                    tab.generation = generation;
                } else {
                    tab.entries.extend(entries);
                }
                if last {
                    tab.space = space;
                }
                if last && let Some(pending) = tab.pending.take() {
                    if pending.keep_state {
                        let generation = tab.generation;
                        tab.set_listing(location, pending.buffer, true);
                        tab.generation = generation;
                    } else {
                        tab.cursor = pending.cursor.filter(|c| tab.entries.iter().any(|e| &e.name == c));
                    }
                    if let Some(h) = pending.history_index {
                        tab.history_index = h;
                    }
                    if let Some(msg) = pending.relocation_notice {
                        events.push(notice_json(NoticeLevel::Warning, Some(ErrorCode::NotFound), msg));
                    }
                }
                events.push(json!({
                    "event": "listing", "panel": side.as_str(), "tab": i, "generation": tab.generation,
                    "complete": last, "total": tab.entries.len(),
                }));
                if last {
                    self.update_watch(side, i, watch);
                }
            }
        }
    }

    /// The directory shown went away: list its nearest existing ancestor instead.
    fn relocate(&mut self, side: Side, i: usize, gone: &Location) {
        let mut ancestors = Vec::new();
        let mut cur = gone.clone();
        while let Some((parent, _)) = self.vfs.parent(&cur) {
            ancestors.push(parent.clone());
            cur = parent;
        }
        if !ancestors.is_empty() {
            let mut p = Pending::navigation(None, true);
            p.relocation_notice = Some(format!("{} no longer exists", self.display_location(gone)));
            self.start_listing(side, i, ancestors, p);
        }
    }

    /// Installs the watch a worker added for the new listing. Releasing the old one does not
    /// resolve a path, so it is safe here.
    fn update_watch(&mut self, side: Side, i: usize, new: Option<WatchId>) {
        let tab = &mut self.session.panels[side.index()].tabs[i];
        if let (Some(watcher), Some(old)) = (&self.watcher, tab.watch.take()) {
            watcher.unwatch(old);
        }
        tab.watch = new;
    }

    /// Watched directories and total references; `None` without a watcher (diagnostics, tests).
    pub fn watch_usage(&self) -> Option<(usize, usize)> {
        self.watcher.as_ref().map(|w| w.usage())
    }

    /// File operations run as background jobs with a handle: the desktop (async listing) and MCP
    /// (FC-MCP-02); the CLI waits for each operation instead.
    fn background(&self) -> bool {
        self.listing.is_some() || self.ctx.background_operations
    }

    /// Large work belongs to workers here (a window or a terminal that must stay alive).
    pub fn is_asynchronous(&self) -> bool {
        self.listing.is_some()
    }

    /// Whether panels show the `..` row ([`Tab::rows`]).
    pub fn parent_row(&self) -> bool {
        self.ctx.parent_row
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// JSON in, JSON out: the wire form used by CLI and MCP.
    /// JSON in, JSON out. In a restricted session this is the path boundary (decision 1):
    /// local paths in the request are virtual and are mapped to the root; every local path in
    /// the response is mapped back and host roots are scrubbed from all text.
    pub fn execute_json(&mut self, request: &str) -> String {
        let response = match CommandEnvelope::parse(request, &self.limits) {
            Ok(mut env) => match self.inbound_params(&env.command.clone(), &mut env.params) {
                Ok(()) => self.execute(&env),
                Err(e) => ResponseEnvelope::error(&env.request_id, e),
            },
            Err(e) => ResponseEnvelope::error("", e),
        };
        let mut v = response.to_json();
        self.outbound(&mut v);
        v.to_string()
    }

    /// Operations that ended and whose end [`Engine::pump`] has not handled yet (the panels are
    /// not refreshed): `operation.list` shows them as ended already.
    pub fn operations_settling(&self) -> bool {
        self.operations.settling()
    }

    /// In-process frontends (GUI, TUI) work with the engine's own locations; they show paths
    /// through [`Engine::display_location`]. Error texts are scrubbed of host roots here too.
    pub fn execute(&mut self, env: &CommandEnvelope) -> ResponseEnvelope {
        let result = match catalog::find(&env.command) {
            None => Err(FcError::new(ErrorCode::UnknownCommand, format!("unknown command {}", env.command))),
            Some(spec) => self
                .ctx
                .check(spec)
                .and_then(|()| match &self.ctx.sandbox {
                    // FC-SB-09: a request names nothing outside the session's sandbox.
                    Some(sb) => sandbox::check_locations(&env.params, &sb.id().as_hex()),
                    None => Ok(()),
                })
                .and_then(|()| self.review_gate(spec, &env.params))
                .and_then(|()| catalog::validate(spec, obj(&env.params), self.ctx.automation))
                .and_then(|()| {
                    if self.cancel.load(Ordering::SeqCst) {
                        return Err(FcError::new(ErrorCode::Cancelled, "cancelled")); // the rest of a cancelled batch
                    }
                    self.drop_idle_writes();
                    let stop = filecraft_vfs::Stop::new(self.cancel.clone());
                    filecraft_vfs::stoppable(stop, || self.dispatch(spec.id, obj(&env.params)))
                }),
        };
        match result {
            Ok(data) => {
                self.log(Level::Debug, &env.command);
                // An operation done at once (CLI); background ones are logged when they end.
                if data["state"].is_string() && data["failed"].is_array() {
                    self.log_operation(&json!({"kind": env.command, "state": data["state"], "report": data, "direct": env.params["direct"]}));
                }
                ResponseEnvelope::ok(&env.request_id, data)
            }
            Err(mut e) => {
                // The code only: messages name files.
                let command = if catalog::find(&env.command).is_some() { &env.command } else { "unknown command" };
                self.log(Level::Warn, format_args!("{command}: {}", e.code.as_str()));
                e.message = self.scrub(&e.message);
                ResponseEnvelope::error(&env.request_id, e)
            }
        }
    }

    // --- ADDON Access Policy: boundary and guards (AP.B) ------------------------------------

    /// The sandbox of a sandbox session.
    pub fn sandbox(&self) -> Option<&Arc<filecraft_sandbox::Shared>> {
        self.ctx.sandbox.as_ref()
    }

    /// The root of the session's sandbox (where both panels start).
    pub fn sandbox_root(&self) -> Option<Location> {
        self.sandbox().map(|s| Location::Sandbox { id: s.id(), rel: filecraft_sandbox::VPath::root().to_rel() })
    }

    /// The client of a sandbox session declares who it is (MCP `clientInfo`, FC-SB-11); recorded
    /// with the sandbox and its journal. Outside a sandbox there is nothing to record.
    pub fn declare_agent(&self, name: &str, version: &str) -> Result<(), FcError> {
        match self.sandbox() {
            Some(sb) => sb.with(|s| s.declare_agent(name, version)),
            None => Ok(()),
        }
    }

    /// What the sandbox indicator shows: the label, else the short ID.
    pub fn sandbox_label(&self) -> Option<String> {
        let sb = self.sandbox()?;
        Some(sb.label().map_or_else(|| sb.id().as_hex()[..8].to_owned(), str::to_owned))
    }

    /// The session's access policy (restricted session), for frontends and the indicator.
    pub fn access_policy(&self) -> Option<&Arc<AccessPolicy>> {
        self.ctx.access.as_ref()
    }

    /// How a frontend shows a location: virtual in a restricted session.
    pub fn display_location(&self, loc: &Location) -> String {
        if self.in_sandbox() {
            return match loc {
                Location::Sandbox { rel, .. } => Self::sandbox_display(rel),
                Location::Archive { container, entry } => format!("{}::{}", self.display_location(container), entry.display_lossy()),
                Location::Local(_) | Location::Git(_) => "?".to_owned(),
            };
        }
        let Some(p) = self.access_policy() else { return loc.display() };
        match loc {
            Location::Local(raw) => p.virtual_of(raw).map_or_else(|| "?".to_owned(), |v| v.to_string()),
            Location::Archive { container, entry } => format!("{}::{}", self.display_location(container), entry.display_lossy()),
            Location::Sandbox { .. } | Location::Git(_) => loc.display(),
        }
    }

    /// What the session may do at `loc` (panel tag, FC-AP-06): `None` when unrestricted, else
    /// `RW`, `RO` or `DENIED` (a synthetic ancestor is `DENIED`: it only leads somewhere).
    pub fn access_label(&self, loc: &Location) -> Option<&'static str> {
        let p = self.access_policy()?;
        let label = match loc {
            Location::Local(raw) => match p.virtual_of(raw) {
                Some(v) if p.allows(Access::Write, &v) => "RW",
                Some(v) if p.allows(Access::Read, &v) => "RO",
                _ => "DENIED",
            },
            Location::Archive { container, .. } => match self.access_label(container) {
                Some("RW") if self.ctx.zip_write && matches!(container.as_ref(), Location::Local(_)) => "RW",
                Some("RW" | "RO") => "RO",
                _ => "DENIED",
            },
            // Not reachable in a restricted session (refused by the guards).
            Location::Git(_) => "DENIED",
            Location::Sandbox { .. } => "DENIED",
        };
        Some(label)
    }

    /// A location typed by the user (address bar, dialogs): virtual in a restricted session.
    pub fn user_location(&self, text: &str) -> Result<Location, FcError> {
        if self.in_sandbox() {
            return self.sandbox_user_location(text);
        }
        match self.access_policy() {
            None => Ok(Location::Local(filecraft_platform::path_to_raw(std::path::Path::new(text)))),
            Some(p) => Ok(Location::Local(p.host_of(&VirtualPath::parse(text.as_bytes())?))),
        }
    }

    fn scrub(&self, text: &str) -> String {
        let Some(p) = self.access_policy() else { return text.to_owned() };
        let mut out = text.to_owned();
        for root in p.root_texts() {
            out = crate::access::scrub_root(&out, &root);
        }
        out
    }

    /// Request side of the boundary: only parameters the command declares as locations are
    /// translated from virtual paths (review P3); nothing else is reinterpreted.
    fn inbound_params(&self, command: &str, params: &mut Value) -> Result<(), FcError> {
        let (Some(spec), Some(map)) = (catalog::find(command), params.as_object_mut()) else { return Ok(()) };
        for p in spec.params.unwrap_or_default() {
            if matches!(p.ty, catalog::ParamType::Location | catalog::ParamType::Locations)
                && let Some(v) = map.get_mut(p.name)
            {
                self.inbound(v)?;
            }
        }
        Ok(())
    }

    /// Every `{"kind":"local", path}` inside a location parameter is a virtual path.
    fn inbound(&self, v: &mut Value) -> Result<(), FcError> {
        let Some(p) = self.access_policy() else { return Ok(()) };
        match v {
            Value::Object(m) => {
                if m.get("kind").and_then(Value::as_str) == Some("local") && (m.contains_key("path") || m.contains_key("path_bytes_hex")) {
                    let raw = raw_field(m, "path")?;
                    let host = p.host_of(&VirtualPath::parse(raw.as_bytes())?);
                    m.remove("path");
                    m.remove("path_bytes_hex");
                    filecraft_model::put_raw_field(m, "path", &host);
                    return Ok(());
                }
                for x in m.values_mut() {
                    self.inbound(x)?;
                }
                Ok(())
            }
            Value::Array(a) => a.iter_mut().try_for_each(|x| self.inbound(x)),
            _ => Ok(()),
        }
    }

    /// Response side of the boundary: local locations become virtual (outside the root they are
    /// redacted), and host roots are scrubbed from every text.
    fn outbound(&self, v: &mut Value) {
        let Some(p) = self.access_policy() else { return };
        match v {
            Value::Object(m) => {
                if m.get("kind").and_then(Value::as_str) == Some("local")
                    && let Ok(raw) = raw_field(m, "path")
                {
                    m.remove("path");
                    m.remove("path_bytes_hex");
                    match p.virtual_of(&raw) {
                        Some(vp) => filecraft_model::put_raw_field(m, "path", &RawPath::from_bytes(vp.to_bytes())),
                        None => {
                            m.insert("redacted".into(), json!(true));
                        }
                    }
                    for (k, x) in m.iter_mut() {
                        if k != "path" && k != "path_bytes_hex" {
                            self.outbound(x);
                        }
                    }
                    return;
                }
                for x in m.values_mut() {
                    self.outbound(x);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| self.outbound(x)),
            Value::String(s) => *s = self.scrub(s),
            _ => {}
        }
    }

    /// The checks below run when a command is accepted, for an early, clear answer; the
    /// operation repeats them through the same scope when it runs (review P1, B11). Unrestricted
    /// sessions have nothing to check here.
    fn restricted(&self) -> bool {
        self.ctx.access.is_some()
    }

    /// A source that is only read (copy, pack, unpack).
    pub(crate) fn guard_read(&self, loc: &Location) -> Result<(), FcError> {
        match loc {
            Location::Local(raw) if self.restricted() => self.scope.entry(raw, filecraft_platform::EntryNeed::Read).map(drop),
            Location::Archive { container, .. } => self.guard_read(container),
            Location::Git(_) if self.restricted() || self.in_sandbox() => {
                Err(FcError::new(ErrorCode::PolicyDenied, "Git mounts are not available in this session"))
            }
            _ => Ok(()),
        }
    }

    /// A directory something is created in (copy/move/unpack destination); a pending grant on
    /// the way is materialised (decision 7).
    fn guard_dest(&self, loc: &Location) -> Result<(), FcError> {
        match loc {
            Location::Local(raw) if self.restricted() => self.scope.dir(raw, filecraft_platform::Need::Write).map(drop),
            Location::Archive { container, .. } => self.guard_change(container),
            Location::Git(_) => Err(FcError::new(ErrorCode::Unsupported, "Git mounts are read-only; copy entries out with F5 (SPEC §17.4)")),
            _ => Ok(()),
        }
    }

    /// A new entry (mkdir, file.write, pack output, rename target): never over a symlink.
    fn guard_new(&self, loc: &Location) -> Result<(), FcError> {
        match loc {
            Location::Local(raw) if self.restricted() => self.scope.entry(raw, filecraft_platform::EntryNeed::New).map(drop),
            Location::Archive { container, .. } => self.guard_change(container),
            Location::Git(_) => Err(FcError::new(ErrorCode::Unsupported, "Git mounts are read-only; copy entries out with F5 (SPEC §17.4)")),
            _ => Ok(()),
        }
    }

    /// An existing entry that is changed, moved or removed: not the root or a grant itself
    /// (ADDON §4.1), not a symlink (ADDON §4).
    fn guard_change(&self, loc: &Location) -> Result<(), FcError> {
        match loc {
            Location::Local(raw) if self.restricted() => self.scope.entry(raw, filecraft_platform::EntryNeed::Change).map(drop),
            Location::Archive { container, .. } => self.guard_change(container),
            Location::Git(_) => Err(FcError::new(ErrorCode::Unsupported, "Git mounts are read-only; copy entries out with F5 (SPEC §17.4)")),
            _ => Ok(()),
        }
    }

    /// F8 in a restricted session (decision 2): only into a trash inside the writable area (the
    /// operation also requires it on the sources' filesystem, when it runs).
    fn guard_trash(&self, trash: &std::path::Path) -> Result<(), FcError> {
        let Some(p) = self.access_policy() else { return Ok(()) };
        let v = p.virtual_of(&filecraft_platform::path_to_raw(trash));
        if v.is_some_and(|v| p.allows(Access::Write, &v)) {
            return Ok(());
        }
        Err(FcError::new(
            ErrorCode::TrashUnavailable,
            "the trash is not available in this session (it lies outside the writable area); Shift+F8 deletes permanently",
        ))
    }

    fn dispatch(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        match id {
            "list_commands" => Ok(json!({
                "commands": catalog::catalog().iter().map(|c| c.to_json(self.ctx.available(c))).collect::<Vec<_>>()
            })),
            "session.inspect" => {
                // One inspect for CLI `inspect` and MCP `inspect_state` (AT-FC-AP-06C): on the wire
                // every path is virtual, so the policy shows the virtual root and logical grants;
                // the real root is only in the desktop's indicator detail (ADDON §5).
                let mut v = self.session.to_json();
                v["access"] = self.ctx.access.as_ref().map_or(Value::Null, |a| a.to_json(true));
                v["sandbox"] = self.session_sandbox();
                Ok(v)
            }
            "panel.focus" => {
                let s = side(p.get("panel").and_then(Value::as_str).ok_or_else(|| invalid("panel required"))?)?;
                self.session.active = s;
                Ok(json!({}))
            }
            "panel.swap" => {
                self.session.panels.swap(0, 1);
                if let Some(s) = self.sync.as_mut() {
                    s.roots.swap(0, 1);
                }
                Ok(json!({}))
            }
            "panel.sync_set" => self.sync_set(p),
            "panel.resize" | "panel.reset_split" | "panel.maximize" | "panel.restore" | "view.quick_search" | "ui.dialog_open"
            | "ui.dialog_close" => self.ui_request(id, p),
            "clipboard.copy_name" | "clipboard.copy_path" => self.copy_text(id == "clipboard.copy_path", p),
            "keymap.list" | "keymap.bind" | "keymap.unbind" | "keymap.reset" => self.keymap_command(id, p),
            "nav.mounts" => self.list_places(),
            "nav.mount_open" => self.open_place(p),
            "selection.set" => self.selection_set(p),
            "file.view" => self.view_open(p),
            "viewer.read" => self.view_read(p),
            "viewer.goto" | "viewer.mode_set" | "viewer.close" => self.view_change(id, p),
            "tab.reorder" => {
                let side = self.target_side(p)?;
                let from = self.tab_index(side, p)?;
                let panel = &mut self.session.panels[side.index()];
                let to = opt_u64(p, "to")?
                    .and_then(|t| usize::try_from(t).ok())
                    .filter(|t| *t < panel.tabs.len())
                    .ok_or_else(|| invalid("no such place for the tab"))?;
                let shown = panel.tabs[panel.active_tab].id;
                let tab = panel.tabs.remove(from);
                panel.tabs.insert(to, tab);
                panel.active_tab = panel.tabs.iter().position(|t| t.id == shown).unwrap_or(0);
                Ok(json!({}))
            }
            "tab.open" => self.tab_open(p),
            "tab.close" => self.tab_close(p),
            "tab.activate" => {
                let side = self.target_side(p)?;
                let i = self.tab_index(side, p)?;
                self.session.panels[side.index()].active_tab = i;
                Ok(json!({}))
            }
            "nav.goto" => {
                let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
                // D-39 (Alt+I): the cursor lands on this name when the listing has it.
                let cursor = if p.contains_key("cursor") { Some(raw_field(p, "cursor")?) } else { None };
                self.navigate(p, loc, cursor, true)
            }
            "nav.enter" => self.enter(p),
            "nav.parent" => self.parent(p),
            "nav.back" => self.history_step(p, -1),
            "nav.forward" => self.history_step(p, 1),
            "nav.refresh" => self.refresh(p),
            "nav.list" => self.list(p),
            "cursor.set" => {
                let name = self.existing_row(p)?;
                self.tab_mut(p)?.cursor = Some(name);
                Ok(json!({}))
            }
            "cursor.move" => self.cursor_move(p),
            "selection.toggle" => {
                let name = self.existing_row(p)?;
                let tab = self.tab_mut(p)?;
                if is_parent_row(&name) {
                    return Ok(json!({})); // `..` is never selected (TC)
                }
                if !tab.selection.remove(&name) {
                    tab.selection.insert(name);
                }
                Ok(json!({}))
            }
            "selection.mask" => {
                let text = p.get("mask").and_then(Value::as_str).ok_or_else(|| invalid("mask required"))?;
                let select = p.get("select").and_then(Value::as_bool).ok_or_else(|| invalid("select must be true or false"))?;
                let dirs = opt_bool(p, "dirs")?.unwrap_or(false);
                let masks: Vec<Vec<char>> = text
                    .split(|c: char| c == ';' || c.is_whitespace())
                    .filter(|m| !m.is_empty())
                    .map(|m| m.to_lowercase().chars().collect())
                    .collect();
                let masks = if masks.is_empty() { vec![vec!['*']] } else { masks };
                let tab = self.tab_mut(p)?;
                let matched: Vec<RawPath> = tab
                    .visible()
                    .filter(|e| !is_parent_row(&e.name) && (dirs || e.kind != EntryKind::Dir))
                    .filter(|e| {
                        let name: Vec<char> = e.name.display_lossy().to_lowercase().chars().collect();
                        masks.iter().any(|m| glob(m, &name))
                    })
                    .map(|e| e.name.clone())
                    .collect();
                let n = matched.len();
                for name in matched {
                    if select {
                        tab.selection.insert(name);
                    } else {
                        tab.selection.remove(&name);
                    }
                }
                Ok(json!({"matched": n}))
            }
            "selection.all" | "selection.invert" | "selection.clear" => {
                let tab = self.tab_mut(p)?;
                match id {
                    "selection.all" => tab.selection = tab.visible().map(|e| e.name.clone()).collect(),
                    "selection.clear" => tab.selection.clear(),
                    _ => tab.selection = tab.visible().filter(|e| !tab.selection.contains(&e.name)).map(|e| e.name.clone()).collect(),
                }
                Ok(json!({}))
            }
            "view.sort_set" => {
                let key = p.get("key").and_then(Value::as_str).ok_or_else(|| invalid("key required"))?;
                let key = SortKey::parse(key).ok_or_else(|| invalid(format!("unknown sort key {key}")))?;
                let descending = opt_bool(p, "descending")?.unwrap_or(false);
                let dirs_first = opt_bool(p, "dirs_first")?;
                let tab = self.tab_mut(p)?;
                tab.sort.key = key;
                tab.sort.descending = descending;
                if let Some(d) = dirs_first {
                    tab.sort.dirs_first = d;
                }
                Ok(json!({}))
            }
            "operation.list" => Ok(self.operations.list()),
            "review.open" => self.review_open(p),
            "review.close" => self.review_close(),
            "review.filter_set" => self.review_filter_set(p),
            "git.mount" => self.git_mount(p),
            "git.open" => self.git_open(p),
            "git.refs" => self.git_refs(p),
            "git.log" => self.git_log(p),
            "git.fetch" => self.git_fetch(p),
            "git.prefetch" => self.git_prefetch(p),
            "git.mounts" => self.git_list_mounts(),
            "serve.start" | "serve.stop" | "serve.status" => self.serve_command(id, p),
            "git.unmount" => self.git_unmount(p),
            "git.cache_remove" => self.git_cache_remove(p),
            "sandbox.create" => self.sandbox_create(p),
            "sandbox.open" => self.sandbox_look(p),
            "sandbox.close" => self.sandbox_look_away(p),
            "sandbox.inspect" => self.sandbox_inspect(p),
            "sandbox.list" => self.sandbox_list(),
            "sandbox.diff" => self.sandbox_diff(p),
            "sandbox.journal" => self.sandbox_journal(p),
            "sandbox.validate" => self.sandbox_validate(p),
            "sandbox.commit" => self.sandbox_commit(p),
            "sandbox.discard" => self.sandbox_discard(p),
            "sandbox.remove" => self.sandbox_remove_record(p),
            "operation.recover" if self.in_sandbox() => {
                Err(FcError::new(ErrorCode::PolicyDenied, "interrupted operations outside the sandbox are recovered only in a normal session"))
            }
            "operation.recover" if p.contains_key("sandbox") => self.sandbox_recover(p),
            "session.save" | "session.restore" if self.in_sandbox() => {
                Err(FcError::new(ErrorCode::PolicyDenied, "a sandbox session neither restores nor saves the panels' session"))
            }
            "operation.recover" if self.ctx.access.is_some() => Err(FcError::new(
                ErrorCode::PolicyDenied,
                "interrupted operations are recovered only in an unrestricted session (they may lie outside this root)",
            )),
            "operation.recover" => {
                let reports = self.ctx.journal_dir.as_deref().map(filecraft_ops::recover).unwrap_or_default();
                self.refresh_all();
                Ok(json!({"reports": reports.iter().map(|r| json!({
                    "journal": Location::Local(filecraft_platform::path_to_raw(&r.journal)).to_json(),
                    "actions": r.actions,
                    "unresolved": r.unresolved,
                })).collect::<Vec<_>>()}))
            }
            "operation.status" => self.operations.status(Self::op_id(p)?),
            "operation.cancel" => self.operations.cancel(Self::op_id(p)?).map(|()| json!({})),
            "operation.pause" => self.operations.set_paused(Self::op_id(p)?, true).map(|()| json!({})),
            "operation.resume" => self.operations.set_paused(Self::op_id(p)?, false).map(|()| json!({})),
            "operation.set_mode" => {
                let mode =
                    p.get("mode").and_then(Value::as_str).and_then(Mode::parse).ok_or_else(|| invalid("mode must be foreground or background"))?;
                self.operations.set_mode(Self::op_id(p)?, mode).map(|()| json!({}))
            }
            "operation.reorder" => {
                let index = opt_u64(p, "index")?.and_then(|i| usize::try_from(i).ok()).ok_or_else(|| invalid("index required"))?;
                self.operations.reorder(Self::op_id(p)?, index).map(|()| json!({}))
            }
            "operation.resolve_collision" => {
                let id = Self::op_id(p)?;
                let request_id = opt_u64(p, "request_id")?.ok_or_else(|| invalid("request_id required"))?;
                let option = p.get("option").and_then(Value::as_str).ok_or_else(|| invalid("option required"))?.to_owned();
                let apply_to_rest = opt_bool(p, "apply_to_rest")?.unwrap_or(false);
                let response = filecraft_model::DecisionResponse { request_id, option, apply_to_rest };
                self.operations.resolve(id, response).map(|()| json!({}))
            }
            "file.mkdir" => self.mkdir(p),
            "archive.pack" => self.pack(p),
            "theme.list" => Ok(self.themes.list(&self.settings)),
            "theme.get" => self.themes.get(p, &self.settings),
            "theme.apply" => self.themes.apply(p, &mut self.settings),
            "theme.preview" => self.themes.preview(p),
            "theme.clone" => self.themes.clone_theme(p),
            "theme.set_token" => self.themes.set_token(p),
            "theme.import" => self.theme_import(p),
            "theme.export" => self.theme_export(p),
            "theme.reset" => self.themes.reset(p, &mut self.settings),
            "toolbar.configure" => {
                let items = p.get("items").cloned().ok_or_else(|| invalid("items required"))?;
                self.settings.set("toolbar", items).map(|()| json!({}))
            }
            "settings.get" => match p.get("key").and_then(Value::as_str) {
                Some(k) => Ok(json!({"key": k, "value": self.settings.get(k)?})),
                None => Ok(json!({"settings": self.settings.all()})),
            },
            "settings.set" => {
                let key = p.get("key").and_then(Value::as_str).ok_or_else(|| invalid("key required"))?;
                let value = p.get("value").cloned().ok_or_else(|| invalid("value required"))?;
                self.settings.set(key, value)?;
                self.apply_setting(key);
                Ok(json!({}))
            }
            "settings.reset" => {
                let key = p.get("key").and_then(Value::as_str);
                self.settings.reset(key)?;
                for k in crate::settings::KEYS {
                    self.apply_setting(k);
                }
                Ok(json!({}))
            }
            "bookmark.list" => {
                let mut marks = self.settings.bookmarks();
                if let Some(pol) = self.access_policy() {
                    // Decision 5: bookmarks outside the root are not shown (nothing is deleted).
                    marks.retain(|b| {
                        Location::from_json(&b["location"])
                            .ok()
                            .as_ref()
                            .and_then(innermost_local)
                            .is_some_and(|h| pol.virtual_of(&filecraft_platform::path_to_raw(&h)).is_some())
                    });
                }
                // D-39: by name (case aside, numbers naturally), and of which kind.
                marks.sort_by(|a, b| {
                    let key = |v: &Value| v["label"].as_str().unwrap_or("").to_lowercase();
                    crate::view::natural_cmp(key(a).as_bytes(), key(b).as_bytes())
                });
                for m in &mut marks {
                    m["kind"] = json!(if m["git"].is_object() { "git" } else { "path" });
                }
                Ok(json!({"bookmarks": marks}))
            }
            "bookmark.add" => {
                let label = p.get("label").and_then(Value::as_str).ok_or_else(|| invalid("label required"))?;
                if label.trim().is_empty() {
                    return Err(invalid("a bookmark needs a name"));
                }
                if let Some(git) = p.get("git") {
                    if p.contains_key("location") {
                        return Err(invalid("a bookmark is a location or a Git repository, not both"));
                    }
                    let drive = drive_letter(p.get("drive"))?;
                    let git = Self::git_bookmark_target(git)?;
                    let id = self.settings.bookmark_add_git(label, git)?;
                    if drive.is_some() {
                        self.settings.bookmark_set_drive(&id, drive)?;
                    }
                    return Ok(json!({"id": id}));
                }
                let drive = drive_letter(p.get("drive"))?;
                let location = match p.get("location") {
                    Some(v) => Location::from_json(v)?,
                    None => self.current(p)?,
                };
                // D-46: a place in a Git mount is kept as address, commit and directory.
                let id = match self.git_bookmark_of(&location)? {
                    Some(git) => self.settings.bookmark_add_git(label, git)?,
                    None => self.settings.bookmark_add(label, &location)?,
                };
                if drive.is_some() {
                    self.settings.bookmark_set_drive(&id, drive)?;
                }
                Ok(json!({"id": id}))
            }
            "bookmark.edit" => {
                let id = p.get("id").and_then(Value::as_str).ok_or_else(|| invalid("id required"))?;
                let location = p.get("location").map(Location::from_json).transpose()?;
                let drive = p.get("drive").map(|d| drive_letter(Some(d))).transpose()?;
                self.settings.bookmark_edit(id, p.get("label").and_then(Value::as_str), location.as_ref())?;
                if let Some(d) = drive {
                    self.settings.bookmark_set_drive(id, d)?;
                }
                Ok(json!({}))
            }
            "bookmark.remove" => {
                let id = p.get("id").and_then(Value::as_str).ok_or_else(|| invalid("id required"))?;
                self.settings.bookmark_remove(id)?;
                Ok(json!({}))
            }
            "bookmark.open" => {
                let id = p.get("id").and_then(Value::as_str).ok_or_else(|| invalid("id required"))?;
                let mark = self.settings.bookmark(id)?;
                if mark["git"].is_object() {
                    return self.git_bookmark_open(p, &mark["git"]);
                }
                let loc = Location::from_json(&mark["location"])?;
                self.navigate(p, loc, None, true)
            }
            "file.stat" => {
                let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
                Ok(json!({"entry": self.vfs.stat(&loc)?.to_json()}))
            }
            "file.read" => self.file_read(p),
            "file.execute" => self.file_execute(p),
            "file.open" => self.file_open(p),
            "file.edit" => self.file_edit(p),
            "shell.open" => self.shell_open(p),
            "terminal.open" => self.terminal_open(p),
            "file.open_with" => self.file_open_with(p),
            "association.list" | "association.set" | "association.remove" | "association.reset" => self.association(id, p),
            "file.find" => self.file_find(p),
            "file.write" => self.file_write(p),
            "file.write_begin" if self.in_sandbox() => self.sandbox_write_begin(p),
            "file.write_chunk" if self.in_sandbox() => self.sandbox_write_chunk(p),
            "file.write_commit" if self.in_sandbox() => self.sandbox_write_commit(p),
            "file.write_abort" if self.in_sandbox() => {
                let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
                self.sb_writes.remove(h).ok_or_else(no_such_write)?;
                Ok(json!({}))
            }
            "file.write_begin" => self.write_begin(p),
            "file.write_chunk" => self.write_chunk(p),
            "file.write_commit" => self.write_commit(p),
            "file.write_abort" => {
                let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
                self.writes.remove(h).map(|_| json!({})).ok_or_else(no_such_write)
            }
            "rename.preview" => self.rename_preview(p),
            "rename.apply" => self.rename_apply(p),
            "session.save" | "session.restore" if self.ctx.access.is_some() => {
                Err(FcError::new(ErrorCode::PolicyDenied, "a restricted session neither restores nor saves the session (decision 5)"))
            }
            "session.save" => self.session_save(),
            "session.restore" => self.session_restore(),
            "archive.unpack" => self.unpack(p),
            "file.copy" => self.transfer(p, false),
            "file.move" => self.transfer(p, true),
            "file.rename" => self.rename(p),
            "file.trash" => self.remove(p, false),
            "file.delete" => self.remove(p, true),
            "tree.children" => self.tree_children(p),
            "view.filter_set" => self.view_filter_set(p),
            "view.mode_set" => {
                let mode = p.get("mode").and_then(Value::as_str).unwrap_or_default();
                let mode = crate::view::ViewMode::parse(mode).ok_or_else(|| {
                    let all: Vec<&str> = crate::view::ViewMode::ALL.iter().map(|m| m.as_str()).collect();
                    invalid(format!("unknown mode `{mode}` ({})", all.join(", ")))
                })?;
                self.tab_mut(p)?.mode = mode;
                Ok(json!({"mode": mode.as_str()}))
            }
            "view.density_set" => self.view_density_set(p),
            "view.colors_set" => self.view_colors_set(p),
            "view.columns_set" => self.view_columns_set(p),
            "view.hidden_set" => {
                let show = opt_bool(p, "show")?.ok_or_else(|| invalid("show required"))?;
                self.tab_mut(p)?.show_hidden = show;
                Ok(json!({}))
            }
            other => Err(FcError::new(ErrorCode::Unimplemented, format!("{other} has no handler"))),
        }
    }

    fn op_id(p: &Map<String, Value>) -> Result<u64, FcError> {
        opt_u64(p, "id")?.ok_or_else(|| invalid("id required"))
    }

    // --- file operations (FC.03) ------------------------------------------------------------

    fn local_path(loc: &Location) -> Result<std::path::PathBuf, FcError> {
        match loc {
            Location::Local(p) => Ok(filecraft_platform::raw_to_path(p)),
            Location::Archive { .. } => Err(FcError::new(ErrorCode::Unsupported, "archives are read-only; copy entries out with F5 (FC-VFS-04)")),
            Location::Sandbox { .. } => Err(FcError::new(ErrorCode::Unsupported, "not available in a sandbox yet (FC.08 step 3b)")),
            Location::Git(_) => Err(FcError::new(ErrorCode::Unsupported, "Git mounts are read-only; copy entries out with F5 (SPEC §17.4)")),
        }
    }

    fn mkdir(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let name = raw_field(p, "name")?;
        let made = self.mkdir_at(p)?;
        // D-44: in the panel's own place the cursor goes to the new directory (the listing that
        // follows keeps it there once the directory shows).
        if !p.contains_key("parent") {
            self.tab_mut(p)?.cursor = Some(name);
        }
        Ok(made)
    }

    fn mkdir_at(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let parent = match p.get("parent") {
            Some(v) => Location::from_json(v)?,
            None => self.current(p)?,
        };
        let name = raw_field(p, "name")?;
        let target = self.vfs.child(&parent, &name)?;
        if matches!(target, Location::Sandbox { .. }) {
            return self.sandbox_mkdir(&target);
        }
        self.guard_new(&target)?;
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        if let Location::Archive { entry, .. } = &target {
            let (zip, _) = self.zip_target(&parent)?;
            let inner = filecraft_vfs::archive::dir_path(entry.as_bytes())?;
            return self.run_zip_edit(p, zip, filecraft_vfs::ZipEdit::Mkdir(inner), filecraft_ops::CollisionPolicy::Fail, Vec::new());
        }
        filecraft_ops::mkdir_in(&*self.scope, &Self::local_path(&target)?)?;
        self.refresh_all();
        Ok(json!({"location": target.to_json()}))
    }

    /// Sources: explicit `sources`, else the target tab's selection, else its cursor entry.
    fn copy_sources(&self, p: &Map<String, Value>) -> Result<Vec<Location>, FcError> {
        if let Some(v) = p.get("sources") {
            let list = v.as_array().ok_or_else(|| invalid("sources must be an array"))?;
            if list.is_empty() {
                return Err(invalid("nothing to copy"));
            }
            return list.iter().map(Location::from_json).collect();
        }
        let tab = self.tab(p)?;
        let here = self.current(p)?;
        let names: Vec<RawPath> = if tab.selection.is_empty() {
            tab.cursor.iter().filter(|c| !is_parent_row(c)).cloned().collect()
        } else {
            tab.selection.iter().cloned().collect()
        };
        if names.is_empty() {
            return Err(invalid("nothing selected and no entry under the cursor"));
        }
        names.iter().map(|n| self.vfs.child(&here, n)).collect()
    }

    /// F8 (to the trash) and Shift+F8 (`permanent`, requires `confirm: true`, FC-FS-06).
    fn remove(&mut self, p: &Map<String, Value>, permanent: bool) -> Result<Value, FcError> {
        if permanent && opt_bool(p, "confirm")? != Some(true) {
            return Err(invalid("permanent delete needs confirm=true"));
        }
        let sources = self.copy_sources(p)?;
        if self.in_sandbox() {
            return self.sandbox_remove(&sources);
        }
        for s in &sources {
            self.guard_change(s)?;
        }
        if let Some(Location::Archive { container, .. }) = sources.first() {
            // In a writable ZIP, F8 and Shift+F8 both remove the entries from the archive.
            let parent = Location::Archive { container: container.clone(), entry: RawPath::from_bytes(b"/".to_vec()) };
            let (zip, _) = self.zip_target(&parent)?;
            let mut paths = Vec::new();
            for s in &sources {
                match s {
                    Location::Archive { container: c, entry } if c == container => paths.push(filecraft_vfs::archive::dir_path(entry.as_bytes())?),
                    _ => return Err(invalid("remove entries of one archive at a time")),
                }
            }
            return self.run_zip_edit(p, zip, filecraft_vfs::ZipEdit::Delete(paths), filecraft_ops::CollisionPolicy::Fail, Vec::new());
        }
        let paths = sources.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
        let trash = self.ctx.home_trash().ok_or_else(|| FcError::new(ErrorCode::TrashUnavailable, "no home directory for the trash"))?;
        if !permanent {
            self.guard_trash(&trash)?;
        }
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        if self.background() {
            let mode = Mode::parse(p.get("mode").and_then(Value::as_str).unwrap_or("foreground")).ok_or_else(|| invalid("mode"))?;
            let kind = if permanent { Kind::Delete } else { Kind::Trash };
            let id = self.operations.submit(kind, paths, trash, filecraft_ops::CollisionPolicy::Fail, false, mode, Lane::Now);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let report = if permanent {
            filecraft_ops::delete_permanently_in(&*self.scope, &paths)
        } else {
            filecraft_ops::trash_in(&*self.scope, &paths, &trash, self.ctx.journal_dir.as_deref())
        };
        for tab in self.session.panels.iter_mut().flat_map(|panel| panel.tabs.iter_mut()) {
            tab.selection.clear();
        }
        self.refresh_all();
        Ok(json!({
            "state": report.state.as_str(),
            "removed": report.copied,
            "failed": report.failed.iter().map(|(path, e)| json!({
                "source": Location::Local(filecraft_platform::path_to_raw(path)).to_json(),
                "error": e.to_json(),
            })).collect::<Vec<_>>(),
        }))
    }

    /// F5 with archive entries as sources: extract, then move into place (`extract::copy_out`).
    fn transfer_out_of_archives(
        &mut self,
        p: &Map<String, Value>,
        sources: Vec<Location>,
        dest: &Location,
        policy: filecraft_ops::CollisionPolicy,
        moving: bool,
    ) -> Result<Value, FcError> {
        let mut remove_after: Option<(std::path::PathBuf, Vec<Vec<u8>>)> = None;
        if moving {
            let Some(Location::Archive { container, .. }) = sources.first() else { return Err(invalid("no sources")) };
            let root = Location::Archive { container: container.clone(), entry: RawPath::from_bytes(b"/".to_vec()) };
            let (zip, _) = self.zip_target(&root)?;
            let mut paths = Vec::new();
            for s in &sources {
                match s {
                    Location::Archive { container: c, entry } if c == container => paths.push(filecraft_vfs::archive::dir_path(entry.as_bytes())?),
                    _ => return Err(invalid("move entries of one archive at a time")),
                }
            }
            remove_after = Some((zip, paths));
        }
        if !sources.iter().all(|s| matches!(s, Location::Archive { .. } | Location::Git(_))) {
            return Err(invalid("copy archive or Git entries and local files in separate operations"));
        }
        let dest_path = Self::local_path(dest)?;
        if self.background() {
            let mode = Mode::parse(p.get("mode").and_then(Value::as_str).unwrap_or("foreground")).ok_or_else(|| invalid("mode"))?;
            let lane = match p.get("start").and_then(Value::as_str).unwrap_or("now") {
                "now" => Lane::Now,
                "queue" => Lane::Queue,
                other => return Err(invalid(format!("unknown start {other}"))),
            };
            let containers: Vec<std::path::PathBuf> = sources.iter().filter_map(innermost_local).collect();
            if let Some((zip, paths)) = remove_after {
                let (vfs, journal, max) = (self.vfs.clone(), self.ctx.journal_dir.clone(), self.vfs.archive_limits().max_entries);
                let scope = self.scope.clone();
                let job: crate::queue::JobFn = Box::new(move |ui| {
                    let opts = filecraft_ops::CopyOptions { policy, journal_dir: journal, scope, ..filecraft_ops::CopyOptions::default() };
                    move_out_of_zip(&vfs, &sources, &dest_path, &opts, ui, &zip, paths, max)
                });
                let id = self.operations.submit_job("move", containers, self.ctx.journal_dir.clone().unwrap_or_default(), job);
                let _ = (mode, lane);
                return Ok(json!({"accepted": true, "operation_id": id}));
            }
            let id = self.operations.submit_extract(sources, containers, dest_path, policy, mode, lane);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let opts = filecraft_ops::CopyOptions {
            policy,
            journal_dir: self.ctx.journal_dir.clone(),
            scope: self.scope.clone(),
            ..filecraft_ops::CopyOptions::default()
        };
        let report = match remove_after {
            Some((zip, paths)) => {
                move_out_of_zip(&self.vfs, &sources, &dest_path, &opts, &mut NonInteractive, &zip, paths, self.vfs.archive_limits().max_entries)?
            }
            None => crate::extract::copy_out(&self.vfs, &sources, &dest_path, &opts, &mut NonInteractive, None)?,
        };
        self.refresh_all();
        Ok(json!({
            "state": report.state.as_str(),
            "copied": report.copied,
            "skipped": report.skipped,
            "failed": report.failed.iter().map(|(path, e)| json!({
                "source": Location::Local(filecraft_platform::path_to_raw(path)).to_json(),
                "error": e.to_json(),
            })).collect::<Vec<_>>(),
        }))
    }

    /// FC-FILE-01: `length` bytes (at most 1 MiB per call) from `offset`, streamed (the file is
    /// never loaded whole); `text` only for valid UTF-8, otherwise `bytes_hex`. Archives too.
    fn file_read(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        const MAX_CHUNK: u64 = 1 << 20;
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        let offset = opt_u64(p, "offset")?.unwrap_or(0);
        let length = opt_u64(p, "length")?.unwrap_or(64 << 10);
        if length > MAX_CHUNK {
            return Err(invalid(format!("length is at most {MAX_CHUNK} bytes per call")));
        }
        let (bytes, eof) = self.vfs.read_at(&loc, offset, length)?;
        let mut out = json!({"offset": offset, "length": bytes.len(), "eof": eof});
        match String::from_utf8(bytes) {
            Ok(text) => out["text"] = json!(text),
            Err(e) => out["bytes_hex"] = json!(e.into_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()),
        }
        Ok(out)
    }

    /// FC-FILE-04: entries under `root` whose name matches `mask` (`*`, `?`, case-insensitive;
    /// several masks separated by `;`), breadth-first, limited in count, depth and time. Symlinks
    /// are not followed; archives are entered only with `include_archives`.
    fn file_find(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let root = match p.get("root") {
            Some(v) => Location::from_json(v)?,
            None => self.current(p)?,
        };
        let masks: Vec<Vec<char>> = p
            .get("mask")
            .and_then(Value::as_str)
            .unwrap_or("*")
            .split(';')
            .map(|m| m.trim().to_lowercase().chars().collect::<Vec<char>>())
            .filter(|m| !m.is_empty())
            .collect();
        let max_depth = opt_u64(p, "max_depth")?.unwrap_or(32);
        let limit = opt_u64(p, "limit")?.unwrap_or(1000).min(10_000);
        let archives = opt_bool(p, "include_archives")?.unwrap_or(false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(opt_u64(p, "max_seconds")?.unwrap_or(10).min(60));
        let mut found = Vec::new();
        let mut queue = std::collections::VecDeque::from([(root, 0u64)]);
        let mut truncated = false;
        while let Some((dir, depth)) = queue.pop_front() {
            if std::time::Instant::now() >= deadline {
                truncated = true;
                break;
            }
            // Also inside a directory or archive that takes long.
            let stop = filecraft_vfs::Stop::new(self.cancel.clone()).until(deadline);
            let listed = filecraft_vfs::stoppable(stop, || self.vfs.list(&dir));
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(FcError::new(ErrorCode::Cancelled, "cancelled"));
            }
            let entries = match listed {
                Ok(e) => e,
                // Where the search starts: "nothing found" would be a lie. (Out of time is not.)
                Err(e) if depth == 0 && std::time::Instant::now() < deadline => return Err(e),
                Err(_) => continue,
            };
            for e in entries {
                let chars: Vec<char> = e.name.display_lossy().to_lowercase().chars().collect();
                let child = self.vfs.child(&dir, &e.name)?;
                if masks.iter().any(|m| glob(m, &chars)) {
                    if found.len() as u64 >= limit {
                        truncated = true;
                        break;
                    }
                    found.push(json!({"location": child.to_json(), "kind": e.kind.as_str(), "size": e.size.known()}));
                }
                if depth < max_depth {
                    if e.kind == EntryKind::Dir {
                        queue.push_back((child, depth + 1));
                    } else if archives && e.kind == EntryKind::File && filecraft_vfs::archive_format(e.name.as_bytes()).is_some() {
                        queue.push_back((Location::Archive { container: Box::new(child), entry: RawPath::from_bytes(b"/".to_vec()) }, depth + 1));
                    }
                }
            }
            if truncated {
                break;
            }
        }
        Ok(json!({"results": found, "truncated": truncated}))
    }

    /// FC-FILE-02: writes a whole file at once (`text` or `bytes_hex`), `mode` create or overwrite.
    fn file_write(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        if self.in_sandbox() {
            let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
            return self.sandbox_file_write(p, &loc);
        }
        let h = self.write_begin(p)?["handle"].as_str().unwrap_or_default().to_owned();
        let mut chunk = p.clone();
        chunk.insert("handle".into(), json!(h));
        if let Err(e) = self.write_chunk(&chunk) {
            self.writes.remove(&h);
            return Err(e);
        }
        self.write_commit(&chunk)
    }

    /// Starts a streamed write: a private staging file next to the target, created through the
    /// target directory's handle, which the write keeps until commit (review P1): nothing is
    /// looked up by path again, and nothing replaces the target before `file.write_commit`.
    fn write_begin(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        let target = Self::local_path(&loc)?;
        self.guard_new(&loc)?;
        let overwrite = match p.get("mode").and_then(Value::as_str).unwrap_or("create") {
            "create" => false,
            "overwrite" => true,
            other => return Err(invalid(format!("mode must be create or overwrite, not {other}"))),
        };
        let (dir, name) = self.scope.entry(&filecraft_platform::path_to_raw(&target), filecraft_platform::EntryNeed::New).map_err(|e| {
            if e.code == ErrorCode::NotFound {
                FcError::new(ErrorCode::NotFound, "the parent directory does not exist (no implicit creation)")
            } else {
                e
            }
        })?;
        let existing = dir.stamp(&name)?;
        if existing.is_some() && !overwrite {
            return Err(FcError::new(ErrorCode::AlreadyExists, "the file exists; use mode overwrite"));
        }
        let examined = match existing {
            None if overwrite => return Err(FcError::new(ErrorCode::NotFound, "nothing to overwrite; use mode create")),
            None => None,
            Some(s) if filecraft_platform::kind_of_mode(s.mode) != EntryKind::File => {
                return Err(FcError::new(ErrorCode::InvalidParams, "only a regular file can be overwritten"));
            }
            Some(s) => Some(filecraft_model::FileIdentity { dev: s.dev, ino: s.ino }),
        };
        // Optimistic check: the caller's idea of the current file (`expected`: size, modified_ns).
        let expected = p.get("expected").cloned();
        if let Some(exp) = &expected {
            check_expected(existing.as_ref(), exp)?;
        }
        if self.writes.len() >= 16 {
            return Err(FcError::new(ErrorCode::Busy, "too many open writes"));
        }
        let handle = format!("w{}-{}", std::process::id(), RENAME_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let stage = RawPath::from_bytes([b".", name.as_bytes(), filecraft_ops::WRITE_STAGE.as_bytes(), handle.as_bytes()].concat());
        // Recorded first, so that a crash leaves nothing unknown. A write loses nothing without
        // the record (only its staging file would stay), so a full or missing journal is no reason
        // to refuse it.
        let journal = self.ctx.journal_dir.as_deref().and_then(|d| {
            let mut j = filecraft_ops::Journal::begin(d, "write").ok()?;
            match j.write_stage(&target.with_file_name(filecraft_platform::raw_to_path(&stage))) {
                Ok(()) => Some(j),
                Err(_) => {
                    j.finish();
                    None
                }
            }
        });
        let file = match dir.create_file(&stage, 0o666) {
            Ok(f) => f,
            Err(e) => {
                if let Some(j) = journal {
                    j.finish();
                }
                return Err(e);
            }
        };
        let used = std::time::Instant::now();
        self.writes.insert(
            handle.clone(),
            StreamedWrite { dir, name, stage, file, target, examined, expected, written: 0, used, journal, published: false },
        );
        Ok(json!({"handle": handle}))
    }

    fn write_chunk(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        const MAX_CHUNK: usize = 1 << 20;
        let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
        let data = match (p.get("text").and_then(Value::as_str), p.get("bytes_hex").and_then(Value::as_str)) {
            (Some(t), None) => t.as_bytes().to_vec(),
            (None, Some(hx)) => decode_hex(hx).ok_or_else(|| invalid("bytes_hex: not hex"))?,
            (None, None) => Vec::new(),
            _ => return Err(invalid("give text or bytes_hex, not both")),
        };
        if data.len() > MAX_CHUNK {
            return Err(invalid("at most 1 MiB per chunk"));
        }
        let w = self.writes.get_mut(h).ok_or_else(no_such_write)?;
        check_offset(p, w.written)?;
        if let Err(e) = std::io::Write::write_all(&mut w.file, &data) {
            // Part of the block may be in the file: the write is over, like in a sandbox.
            self.writes.remove(h);
            return Err(filecraft_platform::io_error(&e, "write (the unfinished file was dropped)"));
        }
        w.written += data.len() as u64;
        w.used = std::time::Instant::now();
        Ok(json!({"written": w.written}))
    }

    /// Ends the streamed writes nobody has touched for the idle time (FC-FILE-02).
    fn drop_idle_writes(&mut self) {
        let idle = self.write_idle;
        self.writes.retain(|_, w| w.used.elapsed() < idle);
        self.sb_writes.retain(|_, (_, _, used)| used.elapsed() < idle);
    }

    /// How long an open `file.write_begin` may stay untouched (default 10 minutes).
    pub fn set_write_idle(&mut self, idle: std::time::Duration) {
        self.write_idle = idle;
    }

    /// Set it to `true` from any thread to stop the command that is running now (a search, a scan
    /// of an archive): it ends with `cancelled`. It stays set until it is set to `false`.
    pub fn canceller(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.cancel.clone()
    }

    /// fsync, check `expected` again, then publish through the kept directory handle: never
    /// replacing for `create`; for `overwrite` atomically, and only the file examined at begin.
    fn write_commit(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
        let mut w = self.writes.remove(h).ok_or_else(no_such_write)?;
        // On any error the write is dropped with its staging file.
        {
            w.file.sync_all().map_err(|e| filecraft_platform::io_error(&e, "fsync"))?;
            filecraft_ops::fault("write.synced");
            let now = w.dir.stamp(&w.name)?;
            if let Some(exp) = &w.expected {
                check_expected(now.as_ref(), exp)?;
            }
            match w.examined {
                None => w.dir.publish_new(&w.stage, &w.name)?,
                Some(examined) => match now {
                    Some(n) if (filecraft_model::FileIdentity { dev: n.dev, ino: n.ino }) == examined => {
                        w.dir.rename(&w.stage, &w.dir, &w.name, true)?;
                        let _ = w.dir.sync();
                    }
                    _ => return Err(FcError::new(ErrorCode::StaleGeneration, "the file was replaced since the write began; nothing replaced")),
                },
            }
            w.published = true;
            filecraft_ops::fault("write.published");
        }
        self.refresh_all();
        Ok(json!({"written": w.written, "location": Location::Local(filecraft_platform::path_to_raw(&w.target)).to_json()}))
    }

    /// Ctrl+M preview (FC-REN-01, FC-MCP-04): new names for the selection (or `names`), with
    /// errors and collisions; nothing on disk changes. Returns a token for `rename.apply`.
    fn rename_preview(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let dir_loc = self.current(p)?;
        let dir = match &dir_loc {
            Location::Local(_) => RenameDir::Local(Self::local_path(&dir_loc)?),
            Location::Sandbox { rel, .. } if self.in_sandbox() => RenameDir::Sandbox(filecraft_sandbox::VPath::from_rel(rel)?),
            _ => return Err(FcError::new(ErrorCode::Unsupported, "Multi-Rename works on local directories and in a sandbox")),
        };
        let tab = self.tab(p)?;
        let names: Vec<RawPath> = match p.get("names").and_then(Value::as_array) {
            Some(list) => list
                .iter()
                .map(|v| v.as_str().map(|s| RawPath::from_bytes(s.as_bytes().to_vec())).ok_or_else(|| invalid("names must be strings")))
                .collect::<Result<_, _>>()?,
            None if !tab.selection.is_empty() => tab.selected().into_iter().map(|e| e.name).collect(),
            None => tab.cursor.iter().filter(|c| !is_parent_row(c)).cloned().collect(),
        };
        if names.is_empty() {
            return Err(invalid("nothing selected"));
        }
        let entries = &tab.entries;
        let items: Vec<filecraft_ops::rename::Item> = names
            .iter()
            .map(|n| {
                let e = entries
                    .iter()
                    .find(|e| &e.name == n)
                    .ok_or_else(|| FcError::new(ErrorCode::NotFound, format!("{} is not in the listing", n.display_lossy())))?;
                Ok(filecraft_ops::rename::Item { name: n.clone(), is_dir: e.kind == EntryKind::Dir, mtime_ns: e.modified_ns.known() })
            })
            .collect::<Result<_, FcError>>()?;
        let others: Vec<RawPath> = entries.iter().map(|e| e.name.clone()).filter(|n| !names.contains(n)).collect();
        let spec = rename_spec(p.get("spec").unwrap_or(&Value::Null))?;
        let renamer = filecraft_ops::rename::Renamer::new(spec, filecraft_platform::local_time_zone())?;
        let rows = filecraft_ops::rename::preview(&renamer, &items, &others);
        let pairs: Vec<(RawPath, RawPath)> = rows.iter().filter_map(|r| r.new.as_ref().ok().map(|n| (r.old.clone(), n.clone()))).collect();
        let token = format!("r{}-{}", std::process::id(), RENAME_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let out = json!({
            "token": token,
            "rows": rows.iter().map(|r| match &r.new {
                Ok(n) => json!({"old": r.old.display_lossy(), "new": n.display_lossy(), "changed": n != &r.old}),
                Err(e) => json!({"old": r.old.display_lossy(), "error": e.to_json()}),
            }).collect::<Vec<_>>(),
            "valid": pairs.len(),
        });
        self.rename_plan = Some((token, (dir, pairs)));
        Ok(out)
    }

    /// Applies the previewed plan (`token`) or undoes the last batch (`undo: true`).
    fn rename_apply(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let (dir, pairs) = if opt_bool(p, "undo")? == Some(true) {
            let last = self.last_rename.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            let (dir, done) = last.ok_or_else(|| invalid("nothing to undo"))?;
            (dir, done.into_iter().map(|(o, n)| (n, o)).collect::<Vec<_>>())
        } else {
            let token = p.get("token").and_then(Value::as_str).ok_or_else(|| invalid("token required (from rename.preview)"))?;
            match self.rename_plan.take() {
                Some((t, (dir, pairs))) if t == token => (dir, pairs),
                other => {
                    self.rename_plan = other;
                    return Err(FcError::new(ErrorCode::StaleGeneration, "unknown or outdated rename plan; preview again"));
                }
            }
        };
        let dir = match dir {
            RenameDir::Sandbox(v) => return self.sandbox_rename_apply(v, pairs),
            RenameDir::Local(dir) => dir,
        };
        for (old, new) in &pairs {
            for name in [old, new] {
                let at = Location::Local(filecraft_platform::path_to_raw(&dir.join(filecraft_platform::raw_to_path(name))));
                if name == old { self.guard_change(&at)? } else { self.guard_new(&at)? }
            }
        }
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        let journal = self.ctx.journal_dir.clone();
        let last = self.last_rename.clone();
        let scope = self.scope.clone();
        let run = move || -> Result<filecraft_ops::rename::Applied, FcError> {
            let applied = filecraft_ops::rename::apply_in(&*scope, &dir, &pairs, journal.as_deref())?;
            *last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((RenameDir::Local(dir), applied.done.clone()));
            Ok(applied)
        };
        if self.background() {
            let job: crate::queue::JobFn = Box::new(move |_ui| {
                run().map(|a| filecraft_ops::Report {
                    state: filecraft_model::OpState::Completed,
                    copied: a.done.len() as u64,
                    skipped: 0,
                    failed: Vec::new(),
                    located: Vec::new(),
                })
            });
            let id = self.operations.submit_job("rename", Vec::new(), std::path::PathBuf::new(), job);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let applied = run()?;
        self.refresh_all();
        Ok(json!({
            "state": "completed",
            "renamed": applied.done.iter().map(|(o, n)| json!({"old": o.display_lossy(), "new": n.display_lossy()})).collect::<Vec<_>>(),
        }))
    }

    /// Whether the last Multi-Rename batch can be undone.
    pub fn rename_undo_available(&self) -> bool {
        self.last_rename.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()
    }

    /// Applies a changed setting that the engine itself uses.
    fn apply_log_level(&self) {
        if let Some(log) = &self.ctx.log {
            let level = self.settings.get("log.level").ok().and_then(|v| v.as_str().and_then(Level::parse));
            // Safe mode keeps more, whatever the settings say; they are not read there.
            log.set_level(if self.ctx.config_dir.is_none() && !self.ctx.headless { Some(Level::Debug) } else { level });
        }
    }

    fn apply_setting(&mut self, key: &str) {
        match key {
            "archives.zip_write" => self.ctx.zip_write = self.settings.get(key).ok().and_then(|v| v.as_bool()).unwrap_or(false),
            "archives.max_depth" => {
                let d = self.settings.get(key).ok().and_then(|v| v.as_u64()).unwrap_or(5);
                self.vfs.set_max_depth(usize::try_from(d).unwrap_or(5));
            }
            "theme" | "appearance" => self.themes.changed(),
            "log.level" => self.apply_log_level(),
            _ => {}
        }
    }

    /// Changes whenever the look (theme, appearance, preview, an edited token) may have changed.
    pub fn theme_generation(&self) -> u64 {
        self.themes.generation()
    }

    /// The theme to show now (FC-THM): a preview, else the saved choice, else FileCraft's.
    pub fn active_theme(&self) -> crate::theme::Theme {
        self.themes.active(&self.settings)
    }

    /// Built-in and user themes, for theme pickers.
    pub fn themes(&self) -> Vec<crate::theme::Theme> {
        self.themes.all()
    }

    /// The directory (or archive folder) above `location`, for breadcrumbs.
    pub fn parent_of(&self, location: &Location) -> Option<Location> {
        self.vfs.parent(location).map(|(parent, _)| parent)
    }

    /// `theme.export` to a location and `theme.import` from one use the ordinary file commands.
    fn theme_export(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let id = p.get("id").and_then(Value::as_str).ok_or_else(|| invalid("id required"))?;
        let text = self.themes.export(id)?;
        let Some(location) = p.get("location") else { return Ok(json!({"id": id, "data": text})) };
        let mut write = Map::new();
        write.insert("location".into(), location.clone());
        write.insert("text".into(), json!(text));
        write.insert("mode".into(), json!("create"));
        self.file_write(&write)?;
        Ok(json!({"id": id}))
    }

    fn theme_import(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let bytes = match (p.get("data").and_then(Value::as_str), p.get("location")) {
            (Some(data), None) => data.as_bytes().to_vec(),
            (None, Some(location)) => {
                let loc = Location::from_json(location)?;
                // One byte over the limit is read so that an oversized file is refused, not cut.
                self.read_task(loc, crate::theme::MAX_THEME_BYTES as u64 + 1)()?.0
            }
            _ => return Err(invalid("give either data or location")),
        };
        self.themes.import(&bytes, p.get("id").and_then(Value::as_str))
    }

    /// A setting's value (for frontends: appearance, theme, terminal choice).
    pub fn setting(&self, key: &str) -> Option<Value> {
        self.settings.get(key).ok()
    }

    fn session_path(&self) -> Result<std::path::PathBuf, FcError> {
        self.ctx
            .state_dir
            .as_ref()
            .map(|d| d.join("session.json"))
            .ok_or_else(|| FcError::new(ErrorCode::UnsupportedContext, "no session storage in this context"))
    }

    /// The command line's history, oldest first (D-48, T3); empty when there is none.
    pub fn command_history(&self) -> Vec<String> {
        let Some(path) = self.ctx.state_dir.as_ref().map(|d| d.join("command-history.json")) else { return Vec::new() };
        // fs-audit: allow (command history: internal state service)
        let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    /// Keeps the command line's history, readable only for the user (commands can hold secrets).
    pub fn save_command_history(&self, lines: &[String]) -> Result<(), FcError> {
        let Some(dir) = &self.ctx.state_dir else { return Ok(()) };
        // fs-audit: allow (command history: internal state service)
        std::fs::create_dir_all(dir).map_err(|e| filecraft_platform::io_error(&e, "create state directory"))?;
        let bytes = serde_json::to_vec_pretty(lines).map_err(|e| invalid(e.to_string()))?;
        fc_atomic::WriteOptions::default()
            .with_new_file_permissions(fc_atomic::NewFilePermissions::Private)
            .atomic_write(&dir.join("command-history.json"), &bytes)
            .map_err(|e| filecraft_platform::io_error(&e, "save the command history"))
    }

    /// Panels, tabs, locations and view settings to `session.json` (atomic save, FC-SET-02).
    fn session_save(&mut self) -> Result<Value, FcError> {
        let path = self.session_path()?;
        let panels: Vec<Value> = self
            .session
            .panels
            .iter()
            .map(|panel| {
                json!({
                    "active_tab": panel.active_tab,
                    "tabs": panel.tabs.iter().filter_map(|t| t.location.as_ref().map(|l| json!({
                        "location": l.to_json(),
                        "sort": {"key": t.sort.key.as_str(), "descending": t.sort.descending, "dirs_first": t.sort.dirs_first},
                        "show_hidden": t.show_hidden,
                        "mode": t.mode.as_str(),
                        "columns": crate::view::columns_json(&t.columns)["columns"],
                        "filter": {"masks": t.filter.masks, "extensions": t.filter.extensions, "kind": t.filter.kind.map(crate::view::FilterKind::as_str)},
                    }))).collect::<Vec<_>>(),
                })
            })
            .collect();
        let doc = json!({"schema": 1, "active_panel": self.session.active.as_str(), "panels": panels});
        if let Some(dir) = path.parent() {
            // fs-audit: allow (session file: internal state service)
            std::fs::create_dir_all(dir).map_err(|e| filecraft_platform::io_error(&e, "create state directory"))?;
        }
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| invalid(e.to_string()))?;
        fc_atomic::atomic_write(&path, &bytes).map_err(|e| filecraft_platform::io_error(&e, "save session"))?;
        Ok(json!({}))
    }

    /// Restores panels and tabs; a missing directory falls back to its nearest existing parent.
    /// Only navigation happens: no operation and no program is started (FC-SET-02).
    fn session_restore(&mut self) -> Result<Value, FcError> {
        let path = self.session_path()?;
        // fs-audit: allow (session file: internal state service)
        let doc: Value = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| invalid("the saved session is damaged"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"restored_tabs": 0})),
            Err(e) => return Err(filecraft_platform::io_error(&e, "read session")),
        };
        let mut restored = 0;
        for (pi, side) in [Side::Left, Side::Right].into_iter().enumerate() {
            let Some(tabs) = doc["panels"][pi]["tabs"].as_array().filter(|t| !t.is_empty()) else { continue };
            let mut new_tabs = Vec::new();
            for t in tabs {
                let Ok(loc) = Location::from_json(&t["location"]) else { continue };
                let mut tab = self.new_tab();
                // Damaged view settings fall back to the defaults one by one (FC-SET-02).
                if let Some(m) = t["mode"].as_str().and_then(crate::view::ViewMode::parse) {
                    tab.mode = m;
                }
                if let Ok(columns) = crate::view::arrange_columns(&tab.columns, &t["columns"]) {
                    tab.columns = columns;
                }
                tab.filter = restored_filter(&t["filter"]);
                if let Some(k) = t["sort"]["key"].as_str().and_then(SortKey::parse) {
                    tab.sort.key = k;
                }
                tab.sort.descending = t["sort"]["descending"].as_bool().unwrap_or(false);
                tab.sort.dirs_first = t["sort"]["dirs_first"].as_bool().unwrap_or(true);
                if let Some(show) = t["show_hidden"].as_bool() {
                    tab.show_hidden = show;
                }
                new_tabs.push((tab, loc));
            }
            if new_tabs.is_empty() {
                continue;
            }
            let active = usize::try_from(doc["panels"][pi]["active_tab"].as_u64().unwrap_or(0)).unwrap_or(0).min(new_tabs.len() - 1);
            let old = std::mem::take(&mut self.session.panels[side.index()].tabs);
            for t in old {
                if let (Some(w), Some(id)) = (&self.watcher, t.watch) {
                    w.unwatch(id);
                }
            }
            for (i, (tab, loc)) in new_tabs.into_iter().enumerate() {
                let mut candidates = vec![loc.clone()];
                let mut cur = loc;
                while let Some((parent, _)) = self.vfs.parent(&cur) {
                    candidates.push(parent.clone());
                    cur = parent;
                }
                self.session.panels[side.index()].tabs.push(tab);
                if self.listing.is_some() {
                    self.start_listing(side, i, candidates, Pending::navigation(None, true));
                } else {
                    let found = candidates.into_iter().find_map(|c| self.vfs.list(&c).ok().map(|e| (c, e)));
                    if let Some((c, entries)) = found {
                        let tab = &mut self.session.panels[side.index()].tabs[i];
                        tab.push_history(c.clone());
                        tab.set_listing(c, entries, false);
                    }
                }
                restored += 1;
            }
            self.session.panels[side.index()].active_tab = active;
        }
        if doc["active_panel"] == "right" {
            self.session.active = Side::Right;
        } else if doc["active_panel"] == "left" {
            self.session.active = Side::Left;
        }
        Ok(json!({"restored_tabs": restored}))
    }

    /// Whether local ZIP archives may be changed (D-27).
    pub fn zip_write(&self) -> bool {
        self.ctx.zip_write
    }

    /// Turns changing local ZIPs on or off, and saves it as a setting (D-27, D-30).
    pub fn set_zip_write(&mut self, on: bool) {
        self.ctx.zip_write = on;
        let _ = self.settings.set("archives.zip_write", json!(on));
    }

    /// The ZIP file and the directory inside it for a write into archive location `loc`, or why
    /// it is read-only (D-27): nested archives and TAR/TAR.GZ always, ZIP unless switched on.
    fn zip_target(&self, loc: &Location) -> Result<(std::path::PathBuf, Vec<u8>), FcError> {
        let Location::Archive { container, entry } = loc else { return Err(invalid("not an archive location")) };
        let Location::Local(path) = container.as_ref() else {
            return Err(FcError::new(ErrorCode::Unsupported, "nested archives are read-only (D-27)"));
        };
        if filecraft_vfs::archive_format(path.as_bytes()) != Some(filecraft_vfs::ArchiveFormat::Zip) {
            return Err(FcError::new(ErrorCode::Unsupported, "TAR and TAR.GZ archives are read-only; copy entries out with F5 (D-27)"));
        }
        if !self.ctx.zip_write {
            return Err(FcError::new(
                ErrorCode::Unsupported,
                "the archive is read-only: writing into ZIP archives is switched off (Tools menu, D-27)",
            ));
        }
        self.guard_change(container)?;
        Ok((filecraft_platform::raw_to_path(path), filecraft_vfs::archive::dir_path(entry.as_bytes())?))
    }

    /// Runs a ZIP change: in the foreground on a worker (desktop) or right away (CLI).
    fn run_zip_edit(
        &mut self,
        p: &Map<String, Value>,
        zip: std::path::PathBuf,
        edit: filecraft_vfs::ZipEdit,
        policy: filecraft_ops::CollisionPolicy,
        delete_after: Vec<std::path::PathBuf>,
    ) -> Result<Value, FcError> {
        let _ = p;
        let max = self.vfs.archive_limits().max_entries;
        if self.background() {
            let mut paths = delete_after.clone();
            paths.push(zip.clone());
            let dest = zip.clone();
            let scope = self.scope.clone();
            let job: crate::queue::JobFn = Box::new(move |ui| zip_job(&*scope, &zip, &edit, policy, &delete_after, max, ui));
            let id = self.operations.submit_job("zip", paths, dest, job);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        if policy == filecraft_ops::CollisionPolicy::Ask {
            return Err(invalid("on_collision=ask needs an interactive frontend"));
        }
        let report = zip_job(&*self.scope, &zip, &edit, policy, &delete_after, max, &mut NonInteractive)?;
        self.refresh_all();
        Ok(report_json(&report))
    }

    /// Alt+F5: packs the selection (or `sources`) into a new ZIP or TAR.GZ `name` in `dest`
    /// (default: the other panel).
    fn pack(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        if self.in_sandbox() {
            return self.sandbox_pack(p);
        }
        let source_locs = self.copy_sources(p)?;
        for s in &source_locs {
            self.guard_read(s)?;
        }
        let sources = source_locs.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
        let dest = self.dest_dir(p)?;
        let name = raw_field(p, "name")?;
        if name.as_bytes().contains(&b'/') || name.as_bytes() == b"." || name.as_bytes() == b".." {
            return Err(invalid("name must be a single file name"));
        }
        let format = match p.get("format").and_then(Value::as_str) {
            Some(f) => filecraft_vfs::PackFormat::parse(f).ok_or_else(|| invalid(format!("unknown format {f} (zip, tar.gz)")))?,
            None => filecraft_vfs::PackFormat::for_name(name.as_bytes())
                .ok_or_else(|| invalid("give format, or a name ending in .zip, .tar.gz or .tgz"))?,
        };
        let out = Self::local_path(&dest)?.join(filecraft_platform::raw_to_path(&name));
        self.guard_new(&Location::Local(filecraft_platform::path_to_raw(&out)))?;
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        if self.background() {
            let mut paths = sources.clone();
            paths.push(out.clone());
            let target = out.clone();
            let scope = self.scope.clone();
            let job: crate::queue::JobFn = Box::new(move |ui| {
                let mut ctl = UiCtl { ui };
                filecraft_vfs::pack_in(&*scope, &sources, &out, format, &mut ctl).map(write_report)
            });
            let id = self.operations.submit_job("pack", paths, target, job);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let report = filecraft_vfs::pack_in(&*self.scope, &sources, &out, format, &mut UiCtl { ui: &mut NonInteractive }).map(write_report)?;
        self.refresh_all();
        let mut v = report_json(&report);
        v["location"] = Location::Local(filecraft_platform::path_to_raw(&out)).to_json();
        Ok(v)
    }

    /// Alt+F9: unpacks an archive (`source`, else the cursor entry) into `dest` (default: the
    /// other panel), optionally into a new subdirectory named after the archive (`subdir`).
    fn unpack(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let source = match p.get("source") {
            Some(v) => Location::from_json(v)?,
            None => {
                let name = self.tab(p)?.cursor.clone().filter(|c| !is_parent_row(c)).ok_or_else(|| invalid("no archive under the cursor"))?;
                self.vfs.child(&self.current(p)?, &name)?
            }
        };
        if self.in_sandbox() {
            return self.sandbox_unpack(p, source);
        }
        let name = match &source {
            Location::Local(path) => filecraft_platform::split_parent(path).map(|(_, n)| n),
            Location::Archive { entry, .. } => entry.as_bytes().rsplit(|&b| b == b'/').next().map(|n| RawPath::from_bytes(n.to_vec())),
            Location::Sandbox { .. } => None,
            Location::Git(g) => g.rel.as_bytes().rsplit(|&b| b == b'/').next().filter(|n| !n.is_empty()).map(|n| RawPath::from_bytes(n.to_vec())),
        }
        .ok_or_else(|| invalid("not an archive"))?;
        let format = filecraft_vfs::archive_format(name.as_bytes()).ok_or_else(|| invalid("not a ZIP, TAR or TAR.GZ archive"))?;
        self.guard_read(&source)?;
        let root = Location::Archive { container: Box::new(source), entry: RawPath::from_bytes(b"/".to_vec()) };
        let dest_loc = self.dest_dir(p)?;
        self.guard_dest(&dest_loc)?;
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        let dest = Self::local_path(&dest_loc)?;
        let into = if opt_bool(p, "subdir")?.unwrap_or(false) {
            let n = name.as_bytes();
            let cut = match format {
                filecraft_vfs::ArchiveFormat::TarGz if n.to_ascii_lowercase().ends_with(b".tar.gz") => 7,
                _ => n.len() - n.iter().rposition(|&b| b == b'.').unwrap_or(n.len()),
            };
            Some(std::ffi::OsString::from(filecraft_platform::raw_to_path(&RawPath::from_bytes(n[..n.len() - cut].to_vec()))))
        } else {
            None
        };
        let interactive = self.listing.is_some();
        let policy = match p.get("on_collision").and_then(Value::as_str).unwrap_or(if interactive { "ask" } else { "fail" }) {
            "ask" if !self.background() => return Err(invalid("on_collision=ask needs an interactive frontend")),
            s => filecraft_ops::CollisionPolicy::parse(s).ok_or_else(|| invalid(format!("unknown on_collision {s}")))?,
        };
        let journal = self.ctx.journal_dir.clone();
        if interactive {
            let vfs = self.vfs.clone();
            let paths: Vec<std::path::PathBuf> = innermost_local(&root).into_iter().chain(std::iter::once(dest.clone())).collect();
            let target = dest.clone();
            let scope = self.scope.clone();
            let job: crate::queue::JobFn = Box::new(move |ui| {
                let opts = filecraft_ops::CopyOptions { policy, journal_dir: journal, scope, ..filecraft_ops::CopyOptions::default() };
                crate::extract::copy_out(&vfs, &[root], &dest, &opts, ui, into.as_deref())
            });
            let id = self.operations.submit_job("unpack", paths, target, job);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let opts = filecraft_ops::CopyOptions { policy, journal_dir: journal, scope: self.scope.clone(), ..filecraft_ops::CopyOptions::default() };
        let report = crate::extract::copy_out(&self.vfs, &[root], &dest, &opts, &mut NonInteractive, into.as_deref())?;
        self.refresh_all();
        Ok(report_json(&report))
    }

    /// `dest` from the parameters, else the other panel's location.
    fn dest_dir(&self, p: &Map<String, Value>) -> Result<Location, FcError> {
        match p.get("dest") {
            Some(v) => Location::from_json(v),
            None => {
                let (side, _) = self.target_tab(p)?;
                let other = match side {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                let panel = &self.session.panels[other.index()];
                panel.tabs[panel.active_tab].location.clone().ok_or_else(|| invalid("the other panel has no location"))
            }
        }
    }

    /// Whether this session may start programs (FC-OPEN-05); without it Enter views a file.
    pub fn can_launch(&self) -> bool {
        self.ctx.allow_launch && self.ctx.access.is_none() && self.ctx.sandbox.is_none()
    }

    /// The program `file.open` left for the frontend to run in its terminal (TUI), taken once.
    pub fn take_foreground(&mut self) -> Option<filecraft_platform::Launch> {
        self.foreground.take()
    }

    /// The shell `terminal.open` left for the frontend's built-in terminal, taken once.
    pub fn take_terminal(&mut self) -> Option<filecraft_platform::Launch> {
        self.terminal.take()
    }

    /// The location of entry `name` inside directory location `dir` (local or archive).
    pub fn child_location(&self, dir: &Location, name: &RawPath) -> Result<Location, FcError> {
        self.vfs.child(dir, name)
    }

    /// A reader of windows of the file at `loc` (offset, length → bytes, end reached), to be
    /// called off the UI thread (the viewer, FC-VWR-01).
    pub fn window_reader(&self, loc: Location) -> WindowReader {
        let vfs = self.vfs.clone();
        std::sync::Arc::new(move |offset, len| vfs.read_at(&loc, offset, len))
    }

    /// The size of the file at `loc`, if known.
    pub fn size_of(&self, loc: &Location) -> Option<u64> {
        self.vfs.stat(loc).ok().and_then(|e| e.size.known())
    }

    /// Reads up to `max` bytes of a file (local or in an archive) on the calling thread: give
    /// the returned task to a worker (the F3 viewer does).
    pub fn read_task(&self, loc: Location, max: u64) -> impl FnOnce() -> Result<(Vec<u8>, bool), FcError> + Send + 'static {
        let vfs = self.vfs.clone();
        move || {
            vfs.with_reader(&loc, u64::MAX, &mut |r| {
                let mut buf = Vec::new();
                std::io::Read::take(r, max + 1).read_to_end(&mut buf).map_err(|e| filecraft_vfs::archive::io_to_fc(&e, "read"))?;
                let truncated = buf.len() as u64 > max;
                buf.truncate(usize::try_from(max).unwrap_or(usize::MAX));
                Ok((buf, truncated))
            })
        }
    }

    fn rename(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let source = match p.get("source") {
            Some(v) => Location::from_json(v)?,
            None => {
                let name = self.tab(p)?.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
                self.vfs.child(&self.current(p)?, &name)?
            }
        };
        let new_name = raw_field(p, "new_name")?;
        if self.in_sandbox() {
            return self.sandbox_rename(p, &source, &new_name);
        }
        if let Some((parent, _)) = self.vfs.parent(&source) {
            self.guard_change(&source)?;
            self.guard_new(&self.vfs.child(&parent, &new_name)?)?;
        }
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        if let Location::Archive { container, entry } = &source {
            let (parent, _) = self.vfs.parent(&source).ok_or_else(|| invalid("no parent"))?;
            let (zip, _) = self.zip_target(&parent)?;
            let from = filecraft_vfs::archive::dir_path(entry.as_bytes())?;
            let to_loc = self.vfs.child(&parent, &new_name)?;
            let to = match &to_loc {
                Location::Archive { entry, .. } => filecraft_vfs::archive::dir_path(entry.as_bytes())?,
                _ => return Err(invalid("rename stays inside the archive")),
            };
            let _ = container;
            return self.run_zip_edit(p, zip, filecraft_vfs::ZipEdit::Rename { from, to }, filecraft_ops::CollisionPolicy::Fail, Vec::new());
        }
        let new_path = filecraft_ops::rename_entry_in(&*self.scope, &Self::local_path(&source)?, &new_name)?;
        let new_loc = Location::Local(filecraft_platform::path_to_raw(&new_path));
        self.refresh_all();
        if p.get("source").is_none() {
            let tab = self.tab_mut(p)?;
            if tab.entries.iter().any(|e| e.name == new_name) {
                tab.cursor = Some(new_name);
            }
        }
        Ok(json!({"location": new_loc.to_json()}))
    }

    /// F5 copy (`moving == false`) and F6 move share sources, destination and policy rules.
    fn transfer(&mut self, p: &Map<String, Value>, moving: bool) -> Result<Value, FcError> {
        let interactive = self.listing.is_some();
        let default_policy = if interactive { "ask" } else { "fail" };
        let policy = match p.get("on_collision").and_then(Value::as_str).unwrap_or(default_policy) {
            "ask" if !self.background() => return Err(invalid("on_collision=ask needs an interactive frontend")),
            s => filecraft_ops::CollisionPolicy::parse(s).ok_or_else(|| invalid(format!("unknown on_collision {s}")))?,
        };
        let sources = self.copy_sources(p)?;
        let dest = match p.get("dest") {
            Some(v) => Location::from_json(v)?,
            None => {
                let (side, _) = self.target_tab(p)?;
                let other = match side {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                let panel = &self.session.panels[other.index()];
                panel.tabs[panel.active_tab].location.clone().ok_or_else(|| invalid("the other panel has no location"))?
            }
        };
        if self.in_sandbox() {
            return self.sandbox_transfer(&sources, &dest, policy, moving);
        }
        for s in &sources {
            if moving { self.guard_change(s)? } else { self.guard_read(s)? }
        }
        self.guard_dest(&dest)?;
        filecraft_ops::fault("engine.guarded"); // after the checks, before any I/O (race tests)
        if sources.iter().any(|s| matches!(s, Location::Archive { .. } | Location::Git(_))) {
            return self.transfer_out_of_archives(p, sources, &dest, policy, moving);
        }
        if matches!(dest, Location::Archive { .. }) {
            let (zip, inner) = self.zip_target(&dest)?;
            let paths = sources.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
            let delete_after = if moving { paths.clone() } else { Vec::new() };
            return self.run_zip_edit(p, zip, filecraft_vfs::ZipEdit::Add { dest: inner, sources: paths }, policy, delete_after);
        }
        let paths = sources.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
        // FC-FS-09: only by an explicit human choice, never for automation.
        // Human-only by the schema (refused for automation before the handler runs).
        let direct = opt_bool(p, "direct")?.unwrap_or(false);
        if self.background() {
            // Desktop: never on the UI thread; foreground/background and queue (FC-FS-10).
            let mode = Mode::parse(p.get("mode").and_then(Value::as_str).unwrap_or("foreground")).ok_or_else(|| invalid("mode"))?;
            let lane = match p.get("start").and_then(Value::as_str).unwrap_or("now") {
                "now" => Lane::Now,
                "queue" => Lane::Queue,
                other => return Err(invalid(format!("unknown start {other}"))),
            };
            let kind = if moving { Kind::Move } else { Kind::Copy };
            let id = self.operations.submit(kind, paths, Self::local_path(&dest)?, policy, direct, mode, lane);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let opts = filecraft_ops::CopyOptions {
            policy,
            journal_dir: self.ctx.journal_dir.clone(),
            direct,
            scope: self.scope.clone(),
            ..filecraft_ops::CopyOptions::default()
        };
        let dest_path = Self::local_path(&dest)?;
        let report = if moving {
            filecraft_ops::run_move(&paths, &dest_path, &opts, &mut NonInteractive)?
        } else {
            let plan = filecraft_ops::plan_copy_in(&*self.scope, &paths, &dest_path)?;
            filecraft_ops::run_copy(&plan, &opts, &mut NonInteractive)
        };
        if moving {
            for tab in self.session.panels.iter_mut().flat_map(|panel| panel.tabs.iter_mut()) {
                tab.selection.clear();
            }
        }
        self.refresh_all();
        Ok(json!({
            "state": report.state.as_str(),
            "copied": report.copied,
            "skipped": report.skipped,
            "failed": report.failed.iter().map(|(path, e)| json!({
                "source": Location::Local(filecraft_platform::path_to_raw(path)).to_json(),
                "error": e.to_json(),
            })).collect::<Vec<_>>(),
        }))
    }

    /// After a change: every tab shows the new state (sync now; async through the workers).
    fn refresh_all(&mut self) {
        for side in [Side::Left, Side::Right] {
            for i in 0..self.session.panels[side.index()].tabs.len() {
                let Some(loc) = self.session.panels[side.index()].tabs[i].location.clone() else { continue };
                if self.listing.is_some() {
                    self.start_listing(side, i, vec![loc], Pending::refresh());
                } else if let Ok(entries) = self.vfs.list(&loc) {
                    self.session.panels[side.index()].tabs[i].set_listing(loc, entries, true);
                }
            }
        }
    }

    // --- targets ---------------------------------------------------------------------------

    fn target_side(&self, p: &Map<String, Value>) -> Result<Side, FcError> {
        match p.get("target") {
            None => Ok(self.session.active),
            Some(Value::Object(t)) => match t.get("panel").and_then(Value::as_str) {
                None | Some("active") => Ok(self.session.active),
                Some(s) => side(s),
            },
            Some(_) => Err(invalid("target must be an object")),
        }
    }

    fn tab_index(&self, side: Side, p: &Map<String, Value>) -> Result<usize, FcError> {
        let panel = &self.session.panels[side.index()];
        let i = opt_u64(p, "index")?.ok_or_else(|| invalid("index required"))?;
        usize::try_from(i).ok().filter(|&i| i < panel.tabs.len()).ok_or_else(|| invalid("no such tab"))
    }

    /// The target tab: `target.tab` if given, else the panel's active tab.
    fn target_tab(&self, p: &Map<String, Value>) -> Result<(Side, usize), FcError> {
        let side = self.target_side(p)?;
        let panel = &self.session.panels[side.index()];
        let tab = match p.get("target").and_then(|t| t.get("tab")) {
            None => panel.active_tab,
            Some(v) => {
                let i = v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| invalid("target.tab"))?;
                if i >= panel.tabs.len() {
                    return Err(invalid("no such tab"));
                }
                i
            }
        };
        Ok((side, tab))
    }

    fn tab(&self, p: &Map<String, Value>) -> Result<&Tab, FcError> {
        let (s, i) = self.target_tab(p)?;
        Ok(&self.session.panels[s.index()].tabs[i])
    }

    fn tab_mut(&mut self, p: &Map<String, Value>) -> Result<&mut Tab, FcError> {
        let (s, i) = self.target_tab(p)?;
        Ok(&mut self.session.panels[s.index()].tabs[i])
    }

    /// `name`/`name_bytes_hex` of an entry in the current listing.
    fn existing_name(&self, p: &Map<String, Value>) -> Result<RawPath, FcError> {
        let name = raw_field(p, "name")?;
        if self.tab(p)?.entries.iter().any(|e| e.name == name) {
            Ok(name)
        } else {
            Err(FcError::new(ErrorCode::NotFound, "no such entry in the current listing"))
        }
    }

    /// Like [`Engine::existing_name`], but also the `..` row where the panel shows one.
    fn existing_row(&self, p: &Map<String, Value>) -> Result<RawPath, FcError> {
        let name = raw_field(p, "name")?;
        if is_parent_row(&name) && self.ctx.parent_row && self.tab(p)?.has_parent() {
            return Ok(name);
        }
        self.existing_name(p)
    }

    // --- navigation ------------------------------------------------------------------------

    /// Lists `loc` first; only a successful listing changes the tab (FC-PNL-01).
    fn navigate(&mut self, p: &Map<String, Value>, loc: Location, cursor: Option<RawPath>, record: bool) -> Result<Value, FcError> {
        if self.listing.is_some() {
            let (side, i) = self.target_tab(p)?;
            self.review_mirror(side, &loc);
            self.sync_follow(side, i, &loc);
            let generation = self.start_listing(side, i, vec![loc], Pending::navigation(cursor, record));
            return Ok(json!({"pending": true, "generation": generation}));
        }
        let entries = self.vfs.list(&loc)?;
        let (side, i) = self.target_tab(p)?;
        self.review_mirror(side, &loc);
        self.sync_follow(side, i, &loc);
        let space = crate::listing::space_of(&loc);
        let tab = self.tab_mut(p)?;
        if record {
            tab.push_history(loc.clone());
        }
        tab.set_listing(loc, entries, false);
        tab.space = space;
        tab.cursor = cursor.filter(|c| tab.entries.iter().any(|e| &e.name == c));
        Ok(json!({"generation": tab.generation}))
    }

    fn current(&self, p: &Map<String, Value>) -> Result<Location, FcError> {
        self.tab(p)?.location.clone().ok_or_else(|| invalid("the tab has no location yet"))
    }

    fn enter(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        if let Some(into) = p.get("into") {
            return self.enter_into(p, into.clone());
        }
        let tab = self.tab(p)?;
        let name = tab.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
        if is_parent_row(&name) {
            return self.parent(p);
        }
        let entry = tab.entries.iter().find(|e| e.name == name).ok_or_else(|| invalid("cursor entry vanished"))?;
        match entry.kind {
            EntryKind::Dir | EntryKind::Symlink => {
                let loc = self.vfs.child(&self.current(p)?, &name)?;
                self.navigate(p, loc, None, true)
            }
            EntryKind::File if filecraft_vfs::archive_format(name.as_bytes()).is_some() => {
                let file = self.vfs.child(&self.current(p)?, &name)?;
                let root = Location::Archive { container: Box::new(file), entry: RawPath::from_bytes(b"/".to_vec()) };
                self.navigate(p, root, None, true)
            }
            _ => Err(FcError::new(ErrorCode::Unimplemented, "opening files (Smart Open) arrives in FC.07")),
        }
    }

    /// D-39 (Alt+O): the directory or archive under the cursor of `target` opens in the panel
    /// `into`; `target` stays where it is. `..` opens the parent there; a plain file is refused.
    fn enter_into(&mut self, p: &Map<String, Value>, into: Value) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        let name = tab.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
        let cur = self.current(p)?;
        let loc = if is_parent_row(&name) {
            self.vfs.parent(&cur).ok_or_else(|| invalid("already at the top"))?.0
        } else {
            let entry = tab.entries.iter().find(|e| e.name == name).ok_or_else(|| invalid("cursor entry vanished"))?;
            match entry.kind {
                EntryKind::Dir | EntryKind::Symlink => self.vfs.child(&cur, &name)?,
                EntryKind::File if filecraft_vfs::archive_format(name.as_bytes()).is_some() => {
                    Location::Archive { container: Box::new(self.vfs.child(&cur, &name)?), entry: RawPath::from_bytes(b"/".to_vec()) }
                }
                _ => return Err(invalid("only a directory or an archive opens in the other panel")),
            }
        };
        let mut q = Map::new();
        q.insert("target".into(), into);
        self.navigate(&q, loc, None, true)
    }

    fn parent(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let cur = self.current(p)?;
        if let (Some(pol), Location::Local(raw)) = (self.access_policy(), &cur)
            && pol.virtual_of(raw).is_some_and(|v| v.is_root())
        {
            return Ok(json!({})); // Parent at the virtual `/` does nothing (FC-AP-03 point 1)
        }
        if self.review_at_root(&cur) {
            return Ok(json!({})); // a review stays inside its two roots (FC-SBCR-02)
        }
        let (parent, name) = self.vfs.parent(&cur).ok_or_else(|| invalid("already at the top"))?;
        self.navigate(p, parent, Some(name), true)
    }

    fn history_step(&mut self, p: &Map<String, Value>, delta: isize) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        let target = tab.history_index.checked_add_signed(delta).filter(|&i| i < tab.history.len());
        let target = target.ok_or_else(|| invalid("no history in that direction"))?;
        let loc = tab.history[target].clone();
        if self.listing.is_some() {
            let (side, i) = self.target_tab(p)?;
            let mut pending = Pending::navigation(None, false);
            pending.history_index = Some(target);
            self.sync_follow(side, i, &loc);
            let generation = self.start_listing(side, i, vec![loc], pending);
            return Ok(json!({"pending": true, "generation": generation}));
        }
        self.navigate(p, loc, None, false)?;
        let tab = self.tab_mut(p)?;
        tab.history_index = target;
        Ok(json!({"generation": tab.generation}))
    }

    fn refresh(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let loc = self.current(p)?;
        if self.listing.is_some() {
            let (side, i) = self.target_tab(p)?;
            let generation = self.start_listing(side, i, vec![loc], Pending::refresh());
            return Ok(json!({"pending": true, "generation": generation}));
        }
        let entries = self.vfs.list(&loc)?;
        let space = crate::listing::space_of(&loc);
        let tab = self.tab_mut(p)?;
        tab.space = space;
        tab.set_listing(loc, entries, true);
        Ok(json!({"generation": tab.generation}))
    }

    /// `tree.children`: the sub-directories of a location, for the tree view. Only real
    /// directories (a symlink never becomes a node, so a tree cannot loop), natural order.
    fn tree_children(&self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        let hidden = opt_bool(p, "hidden")?.unwrap_or(false);
        let limit = opt_u64(p, "limit")?.unwrap_or(1000);
        if limit > MAX_PAGE {
            return Err(invalid(format!("limit must be at most {MAX_PAGE}")));
        }
        let mut dirs: Vec<filecraft_model::Entry> =
            self.vfs.list(&loc)?.into_iter().filter(|e| e.kind == EntryKind::Dir && (hidden || !filecraft_platform::is_hidden(&e.name))).collect();
        crate::view::sort_entries(&mut dirs, crate::view::SortSpec::default());
        let total = dirs.len();
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        dirs.truncate(limit);
        Ok(json!({"total": total, "truncated": total > limit, "entries": dirs.iter().map(|e| e.to_json()).collect::<Vec<_>>()}))
    }

    /// `view.filter_set`: mask, extensions and type of this tab; nothing given clears it.
    fn view_filter_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let mut filter = crate::view::Filter::default();
        if let Some(m) = p.get("mask") {
            let m = m.as_str().ok_or_else(|| invalid("mask must be a string"))?;
            filter.masks = crate::view::Filter::parse_masks(m).map_err(invalid)?;
        }
        if let Some(x) = p.get("extensions") {
            let list = x.as_array().ok_or_else(|| invalid("extensions must be a list of strings"))?;
            for v in list {
                let ext = v.as_str().ok_or_else(|| invalid("extensions must be a list of strings"))?;
                let ext = ext.trim_start_matches('.');
                if ext.is_empty() || ext.len() > 64 || ext.contains(['/', '.', '\0']) {
                    return Err(invalid(format!("not an extension: {ext}")));
                }
                filter.extensions.push(ext.to_lowercase());
            }
        }
        if let Some(k) = p.get("kind") {
            let k = k.as_str().ok_or_else(|| invalid("kind must be a string"))?;
            filter.kind = Some(crate::view::FilterKind::parse(k).ok_or_else(|| invalid(format!("unknown kind {k} (file, dir, link)")))?);
        }
        let tab = self.tab_mut(p)?;
        tab.filter = filter;
        // What the view no longer shows leaves the selection.
        if !tab.selection.is_empty() {
            tab.selection = tab.visible().filter(|e| tab.selection.contains(&e.name)).map(|e| e.name.clone()).collect();
        }
        Ok(crate::view::filter_json(&tab.filter))
    }

    /// `view.columns_set`: the listed columns come first, in that order; the rest follow hidden
    /// (the name column never hides). Without `columns` it only reads them.
    fn view_columns_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let Some(list) = p.get("columns") else {
            return Ok(crate::view::columns_json(&self.tab(p)?.columns));
        };
        let next = crate::view::arrange_columns(&self.tab(p)?.columns, list).map_err(invalid)?;
        let tab = self.tab_mut(p)?;
        tab.columns = next;
        Ok(crate::view::columns_json(&tab.columns))
    }

    /// `view.density_set`: the given sizes (all or nothing), kept as settings; returns them all.
    fn view_density_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        const SIZES: [(&str, &str); 3] =
            [("row_height", "view.row_height"), ("icon_size", "view.icon_size"), ("thumbnail_size", "view.thumbnail_size")];
        let given: Vec<(&str, Value)> = SIZES.iter().filter_map(|(param, key)| p.get(*param).map(|v| (*key, v.clone()))).collect();
        self.settings.set_all(given)?;
        let mut out = Map::new();
        for (param, key) in SIZES {
            out.insert(param.to_owned(), self.settings.get(key)?);
        }
        Ok(Value::Object(out))
    }

    /// `view.colors_set`: switch colouring by type and/or replace its rules; returns both.
    fn view_colors_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let mut now = self.settings.get("view.colors")?;
        let mut changed = false;
        for key in ["enabled", "rules"] {
            if let Some(v) = p.get(key) {
                now[key] = v.clone();
                changed = true;
            }
        }
        if changed {
            self.settings.set("view.colors", now.clone())?;
        }
        Ok(now)
    }

    /// A new tab: the default columns and the hidden switch of the settings (D-41).
    fn new_tab(&self) -> Tab {
        let mut tab = Tab::default();
        tab.show_hidden = self.settings.get("view.show_hidden").ok().and_then(|v| v.as_bool()).unwrap_or(true);
        if let Ok(cols) = self.settings.get("view.columns")
            && cols.as_array().is_some_and(|a| !a.is_empty())
            && let Ok(columns) = crate::view::arrange_columns(&tab.columns, &cols)
        {
            tab.columns = columns;
        }
        tab
    }

    fn list(&self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        if tab.location.is_none() {
            return Err(invalid("the tab has no location yet"));
        }
        let offset = opt_u64(p, "offset")?.unwrap_or(0);
        let limit = opt_u64(p, "limit")?.unwrap_or(1000);
        if limit > MAX_PAGE {
            return Err(invalid(format!("limit must be at most {MAX_PAGE}")));
        }
        let view = tab.rows(false);
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(view.len());
        let end = start.saturating_add(usize::try_from(limit).unwrap_or(usize::MAX)).min(view.len());
        Ok(json!({
            "generation": tab.generation,
            "total": view.len(),
            "missing": tab.missing,
            "offset": start,
            "entries": (start..end).map(|i| view[i].to_json()).collect::<Vec<_>>(),
        }))
    }

    fn cursor_move(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let to = p.get("to").and_then(Value::as_str);
        let by = match p.get("by") {
            None => None,
            Some(v) => Some(v.as_i64().ok_or_else(|| invalid("by must be an integer"))?),
        };
        let parent_row = self.ctx.parent_row;
        let tab = self.tab_mut(p)?;
        let view = tab.rows(parent_row);
        if view.is_empty() {
            tab.cursor = None;
            return Ok(json!({}));
        }
        let last = view.len() - 1;
        let current = tab.cursor.as_ref().and_then(|c| view.iter().position(|e| &e.name == c));
        let index = match (to, by) {
            (Some("first"), None) => 0,
            (Some("last"), None) => last,
            (None, Some(d)) => match current {
                None => 0,
                Some(i) => {
                    let i = i64::try_from(i).unwrap_or(i64::MAX).saturating_add(d);
                    usize::try_from(i.max(0)).unwrap_or(0).min(last)
                }
            },
            _ => return Err(invalid("give either to=first|last or by=<n>")),
        };
        tab.cursor = Some(view[index].name.clone());
        Ok(json!({}))
    }

    fn tab_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let side = self.target_side(p)?;
        let loc = match p.get("location") {
            Some(v) => Location::from_json(v)?,
            None => self.current(p)?,
        };
        // The view of the tab it was opened from (mode and columns; not its filter or marks).
        let mut opened = self.new_tab();
        let from = &self.session.panels[side.index()];
        if let Some(from) = from.tabs.get(from.active_tab) {
            opened.mode = from.mode;
            opened.columns.clone_from(&from.columns);
        }
        if self.listing.is_some() {
            let panel = &mut self.session.panels[side.index()];
            panel.tabs.push(opened);
            panel.active_tab = panel.tabs.len() - 1;
            let i = panel.active_tab;
            let generation = self.start_listing(side, i, vec![loc], Pending::navigation(None, true));
            return Ok(json!({"index": i, "pending": true, "generation": generation}));
        }
        let entries = self.vfs.list(&loc)?;
        let mut tab = opened;
        tab.push_history(loc.clone());
        tab.set_listing(loc, entries, false);
        let panel = &mut self.session.panels[side.index()];
        panel.tabs.push(tab);
        panel.active_tab = panel.tabs.len() - 1;
        Ok(json!({"index": panel.active_tab}))
    }

    fn tab_close(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let side = self.target_side(p)?;
        let i = self.tab_index(side, p)?;
        let panel = &mut self.session.panels[side.index()];
        if panel.tabs.len() == 1 {
            return Err(invalid("a panel keeps at least one tab"));
        }
        let closed = panel.tabs.remove(i);
        if let Some(p) = &closed.pending {
            p.cancel.store(true, Ordering::Relaxed);
        }
        if let (Some(w), Some(id)) = (&self.watcher, closed.watch) {
            w.unwatch(id);
        }
        let panel = &mut self.session.panels[side.index()];
        if panel.active_tab >= panel.tabs.len() || panel.active_tab > i {
            panel.active_tab = panel.active_tab.saturating_sub(1).min(panel.tabs.len() - 1);
        }
        Ok(json!({}))
    }
}

/// The local file an archive location ultimately lives in (for operation conflict checks).
/// The filter of a saved tab; anything that does not parse is left out.
fn restored_filter(v: &Value) -> crate::view::Filter {
    let strings = |key: &str| -> Vec<String> { v[key].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect() };
    let masks = crate::view::Filter::parse_masks(&strings("masks").join(";")).unwrap_or_default();
    let extensions = strings("extensions").into_iter().filter(|x| !x.is_empty() && x.len() <= 64 && !x.contains(['/', '.', '\0'])).collect();
    let kind = v["kind"].as_str().and_then(crate::view::FilterKind::parse);
    crate::view::Filter { masks, extensions, kind }
}

fn innermost_local(loc: &Location) -> Option<std::path::PathBuf> {
    match loc {
        Location::Local(p) => Some(filecraft_platform::raw_to_path(p)),
        Location::Archive { container, .. } => innermost_local(container),
        Location::Sandbox { .. } | Location::Git(_) => None,
    }
}

/// Progress and cancellation of the VFS writers, through an operation's UI.
pub(crate) struct UiCtl<'a> {
    pub(crate) ui: &'a mut dyn filecraft_ops::OpUi,
}

impl filecraft_vfs::ExtractCtl for UiCtl<'_> {
    fn cancelled(&self) -> bool {
        self.ui.cancelled()
    }
    fn progress(&mut self, bytes: u64) {
        let ev = filecraft_model::ProgressEvent { operation_id: 0, done_bytes: bytes, total_bytes: None, done_items: 0, total_items: None };
        self.ui.progress(&ev);
    }
}

pub(crate) fn write_report(r: filecraft_vfs::WriteReport) -> filecraft_ops::Report {
    let state = if r.cancelled {
        filecraft_model::OpState::Cancelled
    } else if r.failed.is_empty() {
        filecraft_model::OpState::Completed
    } else if r.files > 0 {
        filecraft_model::OpState::Partial
    } else {
        filecraft_model::OpState::Failed
    };
    filecraft_ops::Report { state, copied: r.files, skipped: r.skipped, failed: r.failed, located: Vec::new() }
}

pub(crate) fn report_json(r: &filecraft_ops::Report) -> Value {
    json!({
        "state": r.state.as_str(),
        "copied": r.copied,
        "skipped": r.skipped,
        "failed": failures_json(r),
    })
}

/// The failures of a report: host paths as local locations, the rest as given.
pub(crate) fn failures_json(r: &filecraft_ops::Report) -> Vec<Value> {
    r.failed
        .iter()
        .map(|(path, e)| (Location::Local(filecraft_platform::path_to_raw(path)), e))
        .chain(r.located.iter().map(|(l, e)| (l.clone(), e)))
        .map(|(l, e)| json!({"source": l.to_json(), "error": e.to_json()}))
        .collect()
}

/// Shares one operation UI between progress (during writing) and collision questions (during
/// planning); the two never run at the same time.
struct CellCtl<'a, 'b>(&'a std::cell::RefCell<&'b mut dyn filecraft_ops::OpUi>);

impl filecraft_vfs::ExtractCtl for CellCtl<'_, '_> {
    fn cancelled(&self) -> bool {
        self.0.borrow().cancelled()
    }
    fn progress(&mut self, bytes: u64) {
        let ev = filecraft_model::ProgressEvent { operation_id: 0, done_bytes: bytes, total_bytes: None, done_items: 0, total_items: None };
        self.0.borrow_mut().progress(&ev);
    }
}

/// A ZIP change with collisions decided by `policy` (asking through `ui` for `ask`), then the
/// local sources of a move removed when everything went in.
fn zip_job(
    scope: &dyn filecraft_platform::Scope,
    zip: &std::path::Path,
    edit: &filecraft_vfs::ZipEdit,
    policy: filecraft_ops::CollisionPolicy,
    delete_after: &[std::path::PathBuf],
    max_entries: u64,
    ui: &mut dyn filecraft_ops::OpUi,
) -> Result<filecraft_ops::Report, FcError> {
    use filecraft_ops::CollisionPolicy as P;
    use filecraft_vfs::Choice;
    let mut rule: Option<Choice> = match policy {
        P::Overwrite => Some(Choice::Overwrite),
        P::Skip => Some(Choice::Skip),
        P::Ask => None,
        _ => Some(Choice::Cancel),
    };
    let cell = std::cell::RefCell::new(ui);
    let mut asked = 0u64;
    let mut decide = |name: &[u8]| -> Choice {
        if let Some(c) = rule {
            return c;
        }
        asked += 1;
        let req = filecraft_model::DecisionRequest {
            id: asked,
            operation_id: None,
            kind: "collision".into(),
            message: format!("{} already exists in the archive.", String::from_utf8_lossy(name)),
            subject: None,
            options: [("overwrite", "Overwrite"), ("skip", "Skip"), ("cancel", "Cancel")]
                .iter()
                .map(|(i, l)| filecraft_model::DecisionOption::new(i, l))
                .collect(),
            apply_to_rest: true,
        };
        let a = cell.borrow_mut().decide(&req);
        let c = match a.option.as_str() {
            "overwrite" => Choice::Overwrite,
            "skip" => Choice::Skip,
            _ => Choice::Cancel,
        };
        if a.apply_to_rest {
            rule = Some(c);
        }
        c
    };
    let r = filecraft_vfs::zip_edit_in(scope, zip, edit, max_entries, &mut CellCtl(&cell), &mut decide)?;
    let clean = !r.cancelled && r.failed.is_empty() && r.skipped == 0;
    let mut report = write_report(r);
    if clean && !delete_after.is_empty() {
        let removed = filecraft_ops::delete_permanently_in(scope, delete_after);
        report.failed.extend(removed.failed);
    }
    Ok(report)
}

/// F6 out of a writable ZIP: copy out, then remove the entries if everything arrived.
#[allow(clippy::too_many_arguments)]
fn move_out_of_zip(
    vfs: &filecraft_vfs::Vfs,
    sources: &[Location],
    dest: &std::path::Path,
    opts: &filecraft_ops::CopyOptions,
    ui: &mut dyn filecraft_ops::OpUi,
    zip: &std::path::Path,
    paths: Vec<Vec<u8>>,
    max_entries: u64,
) -> Result<filecraft_ops::Report, FcError> {
    let mut report = crate::extract::copy_out(vfs, sources, dest, opts, ui, None)?;
    if report.state == filecraft_model::OpState::Completed && report.failed.is_empty() && report.skipped == 0 {
        let r = filecraft_vfs::zip_edit_in(&*opts.scope, zip, &filecraft_vfs::ZipEdit::Delete(paths), max_entries, &mut UiCtl { ui }, &mut |_| {
            filecraft_vfs::Choice::Cancel
        })?;
        report.failed.extend(r.failed);
    }
    Ok(report)
}

pub(crate) static RENAME_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The `spec` object of `rename.preview`; missing fields take Total Commander's defaults.
fn rename_spec(v: &Value) -> Result<filecraft_ops::rename::RenameSpec, FcError> {
    let mut s = filecraft_ops::rename::RenameSpec::default();
    if v.is_null() {
        return Ok(s);
    }
    let o = v.as_object().ok_or_else(|| invalid("spec must be an object"))?;
    let text = |k: &str, into: &mut String| -> Result<(), FcError> {
        if let Some(x) = o.get(k) {
            *into = x.as_str().ok_or_else(|| invalid(format!("{k} must be text")))?.to_owned();
        }
        Ok(())
    };
    text("name_mask", &mut s.name_mask)?;
    text("ext_mask", &mut s.ext_mask)?;
    text("search", &mut s.search)?;
    text("replace", &mut s.replace)?;
    s.regex = o.get("regex").and_then(Value::as_bool).unwrap_or(false);
    s.case_sensitive = o.get("case_sensitive").and_then(Value::as_bool).unwrap_or(false);
    if let Some(c) = o.get("case") {
        s.case = c
            .as_str()
            .and_then(filecraft_ops::rename::Case::parse)
            .ok_or_else(|| invalid("case: unchanged, lower, upper, first_upper or words_upper"))?;
    }
    if let Some(n) = o.get("counter_start") {
        s.counter_start = n.as_i64().ok_or_else(|| invalid("counter_start must be a number"))?;
    }
    if let Some(n) = o.get("counter_step") {
        s.counter_step = n.as_i64().ok_or_else(|| invalid("counter_step must be a number"))?;
    }
    if let Some(n) = o.get("counter_digits") {
        s.counter_digits =
            n.as_u64().filter(|d| (1..=10).contains(d)).and_then(|d| usize::try_from(d).ok()).ok_or_else(|| invalid("counter_digits 1..10"))?;
    }
    Ok(s)
}

/// An open `file.write_begin`: the target directory's handle (kept until commit), the target
/// name, the open staging file and what was examined at begin.
struct StreamedWrite {
    dir: filecraft_platform::DirHandle,
    name: RawPath,
    stage: RawPath,
    file: std::fs::File,
    target: std::path::PathBuf,
    /// The file to be replaced (`overwrite`), as examined at begin.
    examined: Option<filecraft_model::FileIdentity>,
    expected: Option<Value>,
    written: u64,
    /// The last call that used it: an abandoned one ends by itself.
    used: std::time::Instant,
    /// Names the staging file for recovery after a crash.
    journal: Option<filecraft_ops::Journal>,
    published: bool,
}

/// An open `file.write_begin` nobody uses ends after this time.
const WRITE_IDLE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn no_such_write() -> FcError {
    FcError::new(ErrorCode::NotFound, format!("no such write (an unused one ends after {} minutes)", WRITE_IDLE.as_secs() / 60))
}

/// `offset`, when the caller gives it, is where the next block goes: a block sent twice (its
/// answer got lost) is not written twice.
fn check_offset(p: &Map<String, Value>, written: u64) -> Result<(), FcError> {
    match opt_u64(p, "offset")? {
        Some(at) if at != written => Err(invalid(format!("the next block goes to offset {written}, not {at}"))),
        _ => Ok(()),
    }
}

/// Unless published, removes the staging file (while it is still the one this write created).
impl Drop for StreamedWrite {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;
        let journal = self.journal.take();
        if self.published {
            if let Some(j) = journal {
                j.finish();
            }
            return;
        }
        let ours = self.file.metadata().ok().map(|m| (m.dev(), m.ino()));
        if let (Some(ours), Ok(Some(now))) = (ours, self.dir.stamp(&self.stage))
            && (now.dev, now.ino) == ours
        {
            let _ = self.dir.unlink(&self.stage);
        }
        if let Some(j) = journal {
            j.finish();
        }
    }
}

/// `expected` = `{"size": n, "modified_ns": t}` (either or both) must match the target now.
fn check_expected(now: Option<&filecraft_platform::FileStamp>, exp: &Value) -> Result<(), FcError> {
    let Some(m) = now else { return Err(FcError::new(ErrorCode::NotFound, "the file is gone (expected does not match)")) };
    let size_ok = exp["size"].as_u64().is_none_or(|s| s == m.size);
    let time_ok = exp["modified_ns"].as_i64().is_none_or(|t| i128::from(t) == m.mtime_ns);
    if size_ok && time_ok {
        Ok(())
    } else {
        Err(FcError::new(ErrorCode::StaleGeneration, "the file changed since it was read (expected does not match)"))
    }
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// `*` and `?` over characters (already lowercased).
/// D-44: a drive letter `"C"`..`"Z"` (either case) or `null`; anything else is refused.
fn drive_letter(v: Option<&Value>) -> Result<Option<char>, FcError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let mut chars = s.chars();
            match (chars.next().map(|c| c.to_ascii_uppercase()), chars.next()) {
                (Some(c @ 'C'..='Z'), None) => Ok(Some(c)),
                _ => Err(invalid(format!("a drive is one letter C to Z, not {s:?}"))),
            }
        }
        Some(other) => Err(invalid(format!("a drive is one letter C to Z or null, not {other}"))),
    }
}

fn glob(mask: &[char], name: &[char]) -> bool {
    let (mut m, mut n) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while n < name.len() {
        if m < mask.len() && (mask[m] == '?' || mask[m] == name[n]) {
            m += 1;
            n += 1;
        } else if m < mask.len() && mask[m] == '*' {
            star = Some(m);
            mark = n;
            m += 1;
        } else if let Some(s) = star {
            m = s + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    mask[m..].iter().all(|&c| c == '*')
}
