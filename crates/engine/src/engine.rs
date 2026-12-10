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

use crate::catalog;
use crate::context::Context;
use crate::listing::{Job, JobResult, ListingService, Waker, WakerSlot};
use crate::queue::{Kind, Lane, Mode, Operations};
use crate::session::{Pending, Session, Side, Tab, is_parent_row};
use crate::view::SortKey;

const MAX_PAGE: u64 = 10_000;

pub struct Engine {
    ctx: Context,
    vfs: Arc<Vfs>,
    session: Session,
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
}

/// The frontend of a synchronous run (CLI/MCP): no questions (the policy must decide), no
/// cancellation.
struct NonInteractive;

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
        let mut vfs = match ctx.read_roots.take() {
            None => Vfs::unrestricted(),
            Some(roots) => Vfs::rooted(roots),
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
        let operations = Operations::new(waker.clone(), ctx.journal_dir.clone(), vfs.clone());
        Engine {
            ctx,
            vfs,
            session: Session::default(),
            limits: Limits::default(),
            waker,
            listing,
            watcher,
            watch_events,
            queued: Vec::new(),
            operations,
        }
    }

    /// The host's wake-up callback (e.g. a winit event-loop proxy): called from worker threads
    /// whenever [`Engine::pump`] has something to deliver. Nothing polls (FC-ECO-01).
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker.set(waker);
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
        let (op_events, finished) = self.operations.events();
        events.extend(op_events);
        if finished {
            self.refresh_all();
        }
        self.operations.schedule();
        events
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
                events.push(notice_json(NoticeLevel::Error, Some(error.code), error.message.clone()));
                if pending.keep_state && matches!(error.code, ErrorCode::NotFound | ErrorCode::NotADirectory) {
                    self.relocate(side, i, &pending.requested);
                }
            }
            JobResult::Batch { location, entries, first, last, watch, .. } => {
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
            p.relocation_notice = Some(format!("{} no longer exists", gone.display()));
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

    /// Whether panels show the `..` row ([`Tab::rows`]).
    pub fn parent_row(&self) -> bool {
        self.ctx.parent_row
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// JSON in, JSON out: the wire form used by CLI and MCP.
    pub fn execute_json(&mut self, request: &str) -> String {
        let response = match CommandEnvelope::parse(request, &self.limits) {
            Ok(env) => self.execute(&env),
            Err(e) => ResponseEnvelope::error("", e),
        };
        response.to_json().to_string()
    }

    pub fn execute(&mut self, env: &CommandEnvelope) -> ResponseEnvelope {
        let result = match catalog::find(&env.command) {
            None => Err(FcError::new(ErrorCode::UnknownCommand, format!("unknown command {}", env.command))),
            Some(spec) => self.ctx.check(spec).and_then(|()| self.dispatch(spec.id, obj(&env.params))),
        };
        match result {
            Ok(data) => ResponseEnvelope::ok(&env.request_id, data),
            Err(e) => ResponseEnvelope::error(&env.request_id, e),
        }
    }

    fn dispatch(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        match id {
            "list_commands" => Ok(json!({
                "commands": catalog::catalog().iter().map(|c| c.to_json(self.ctx.available(c))).collect::<Vec<_>>()
            })),
            "session.inspect" => Ok(self.session.to_json()),
            "panel.focus" => {
                let s = side(p.get("panel").and_then(Value::as_str).ok_or_else(|| invalid("panel required"))?)?;
                self.session.active = s;
                Ok(json!({}))
            }
            "panel.swap" => {
                self.session.panels.swap(0, 1);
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
                self.navigate(p, loc, None, true)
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
            "selection.all" | "selection.invert" | "selection.clear" => {
                let tab = self.tab_mut(p)?;
                let visible: Vec<RawPath> = tab.view().into_iter().map(|e| e.name).collect();
                match id {
                    "selection.all" => tab.selection = visible.into_iter().collect(),
                    "selection.clear" => tab.selection.clear(),
                    _ => tab.selection = visible.into_iter().filter(|n| !tab.selection.contains(n)).collect(),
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
            "file.mkdir" | "file.copy" | "file.move" | "file.rename" | "file.trash" | "file.delete" | "operation.recover" if self.ctx.automation => {
                Err(FcError::new(
                    ErrorCode::PolicyDenied,
                    "writes under automation roots are refused until kernel-checked write roots arrive (FC.09)",
                ))
            }
            "operation.list" => Ok(self.operations.list()),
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
            "file.copy" => self.transfer(p, false),
            "file.move" => self.transfer(p, true),
            "file.rename" => self.rename(p),
            "file.trash" => self.remove(p, false),
            "file.delete" => self.remove(p, true),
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
            Location::Sandbox { .. } => Err(FcError::new(ErrorCode::Unimplemented, "SandboxFS arrives in FC.08")),
        }
    }

    fn mkdir(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let parent = match p.get("parent") {
            Some(v) => Location::from_json(v)?,
            None => self.current(p)?,
        };
        let name = raw_field(p, "name")?;
        let target = self.vfs.child(&parent, &name)?;
        filecraft_ops::mkdir(&Self::local_path(&target)?)?;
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
        let paths = self.copy_sources(p)?.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
        let trash = self.ctx.home_trash().ok_or_else(|| FcError::new(ErrorCode::TrashUnavailable, "no home directory for the trash"))?;
        if self.listing.is_some() {
            let mode = Mode::parse(p.get("mode").and_then(Value::as_str).unwrap_or("foreground")).ok_or_else(|| invalid("mode"))?;
            let kind = if permanent { Kind::Delete } else { Kind::Trash };
            let id = self.operations.submit(kind, paths, trash, filecraft_ops::CollisionPolicy::Fail, false, mode, Lane::Now);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let report =
            if permanent { filecraft_ops::delete_permanently(&paths) } else { filecraft_ops::trash(&paths, &trash, self.ctx.journal_dir.as_deref()) };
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
        if moving {
            return Err(FcError::new(ErrorCode::Unsupported, "archives are read-only: entries can be copied out (F5), not moved (FC-VFS-04)"));
        }
        if !sources.iter().all(|s| matches!(s, Location::Archive { .. })) {
            return Err(invalid("copy archive entries and local files in separate operations"));
        }
        let dest_path = Self::local_path(dest)?;
        if self.listing.is_some() {
            let mode = Mode::parse(p.get("mode").and_then(Value::as_str).unwrap_or("foreground")).ok_or_else(|| invalid("mode"))?;
            let lane = match p.get("start").and_then(Value::as_str).unwrap_or("now") {
                "now" => Lane::Now,
                "queue" => Lane::Queue,
                other => return Err(invalid(format!("unknown start {other}"))),
            };
            let containers = sources.iter().filter_map(innermost_local).collect();
            let id = self.operations.submit_extract(sources, containers, dest_path, policy, mode, lane);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let opts = filecraft_ops::CopyOptions { policy, journal_dir: self.ctx.journal_dir.clone(), ..filecraft_ops::CopyOptions::default() };
        let report = crate::extract::copy_out(&self.vfs, &sources, &dest_path, &opts, &mut NonInteractive)?;
        self.refresh_all();
        Ok(json!({
            "state": report.state.as_str(),
            "copied": report.copied,
            "skipped": report.skipped,
            "failed": report.failed.iter().map(|(path, e)| json!({
                "source": path.to_string_lossy(),
                "error": e.to_json(),
            })).collect::<Vec<_>>(),
        }))
    }

    /// The location of entry `name` inside directory location `dir` (local or archive).
    pub fn child_location(&self, dir: &Location, name: &RawPath) -> Result<Location, FcError> {
        self.vfs.child(dir, name)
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
        let new_path = filecraft_ops::rename_entry(&Self::local_path(&source)?, &new_name)?;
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
            "ask" if !interactive => return Err(invalid("on_collision=ask needs an interactive frontend")),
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
        if sources.iter().any(|s| matches!(s, Location::Archive { .. })) {
            return self.transfer_out_of_archives(p, sources, &dest, policy, moving);
        }
        let paths = sources.iter().map(Self::local_path).collect::<Result<Vec<_>, _>>()?;
        // FC-FS-09: only by an explicit human choice; automation never gets here (writes refused).
        let direct = opt_bool(p, "direct")?.unwrap_or(false);
        if self.listing.is_some() {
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
        let opts = filecraft_ops::CopyOptions { policy, journal_dir: self.ctx.journal_dir.clone(), direct, ..filecraft_ops::CopyOptions::default() };
        let dest_path = Self::local_path(&dest)?;
        let report = if moving {
            filecraft_ops::run_move(&paths, &dest_path, &opts, &mut NonInteractive)?
        } else {
            let plan = filecraft_ops::plan_copy(&paths, &dest_path)?;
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
            let generation = self.start_listing(side, i, vec![loc], Pending::navigation(cursor, record));
            return Ok(json!({"pending": true, "generation": generation}));
        }
        let entries = self.vfs.list(&loc)?;
        let tab = self.tab_mut(p)?;
        if record {
            tab.push_history(loc.clone());
        }
        tab.set_listing(loc, entries, false);
        tab.cursor = cursor.filter(|c| tab.entries.iter().any(|e| &e.name == c));
        Ok(json!({"generation": tab.generation}))
    }

    fn current(&self, p: &Map<String, Value>) -> Result<Location, FcError> {
        self.tab(p)?.location.clone().ok_or_else(|| invalid("the tab has no location yet"))
    }

    fn enter(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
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

    fn parent(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let cur = self.current(p)?;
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
        let tab = self.tab_mut(p)?;
        tab.set_listing(loc, entries, true);
        Ok(json!({"generation": tab.generation}))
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
        let view = tab.view();
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(view.len());
        let end = start.saturating_add(usize::try_from(limit).unwrap_or(usize::MAX)).min(view.len());
        Ok(json!({
            "generation": tab.generation,
            "total": view.len(),
            "offset": start,
            "entries": view[start..end].iter().map(|e| e.to_json()).collect::<Vec<_>>(),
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
        if self.listing.is_some() {
            let panel = &mut self.session.panels[side.index()];
            panel.tabs.push(Tab::default());
            panel.active_tab = panel.tabs.len() - 1;
            let i = panel.active_tab;
            let generation = self.start_listing(side, i, vec![loc], Pending::navigation(None, true));
            return Ok(json!({"index": i, "pending": true, "generation": generation}));
        }
        let entries = self.vfs.list(&loc)?;
        let mut tab = Tab::default();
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
fn innermost_local(loc: &Location) -> Option<std::path::PathBuf> {
    match loc {
        Location::Local(p) => Some(filecraft_platform::raw_to_path(p)),
        Location::Archive { container, .. } => innermost_local(container),
        Location::Sandbox { .. } => None,
    }
}
