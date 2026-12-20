//! Foreground/background operations and the queue (FC-FS-10, FC-FS-08, FC-ARC-03).
//!
//! Every operation runs on its own worker thread, never on the UI thread. The scheduler starts
//! queued operations one at a time ("queue" lane, like F2 in Total Commander) and "now"
//! operations in parallel, with at most [`MAX_RUNNING`] at once (ECO) and never two operations
//! whose paths overlap. Questions, pauses and progress go through shared state; the host is woken
//! by the engine's waker and picks events up in `Engine::pump`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, FcError, Location, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi};
use serde_json::{Value, json};

use crate::listing::WakerSlot;
use filecraft_vfs::Vfs;

pub const MAX_RUNNING: usize = 2;
const PROGRESS_WAKE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Copy,
    Move,
    Trash,
    Delete,
    /// A one-off job (pack, unpack, ZIP change) named for `operation.list`.
    Job(&'static str),
}

/// Work for a [`Kind::Job`] operation, run on its worker thread.
pub type JobFn = Box<dyn FnOnce(&mut dyn OpUi) -> Result<filecraft_ops::Report, FcError> + Send>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Queue,
    Now,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Foreground,
    Background,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "foreground" => Some(Mode::Foreground),
            "background" => Some(Mode::Background),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Mode::Foreground => "foreground",
            Mode::Background => "background",
        }
    }
}

struct Status {
    state: OpState,
    progress: ProgressEvent,
    decision: Option<DecisionRequest>,
    answer: Option<DecisionResponse>,
    report: Option<Value>,
    version: u64,
}

struct Shared {
    status: Mutex<Status>,
    cond: Condvar,
    cancel: AtomicBool,
    pause: AtomicBool,
    waker: WakerSlot,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        {
            let mut s = self.lock();
            f(&mut s);
            s.version += 1;
        }
        self.cond.notify_all();
        self.waker.wake();
    }
}

/// The worker thread's side of [`OpUi`]: blocks on decisions and pauses, publishes progress.
struct ThreadUi {
    shared: Arc<Shared>,
    last_wake: Instant,
}

impl OpUi for ThreadUi {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        self.shared.update(|s| {
            s.state = OpState::WaitingDecisionRunning;
            s.decision = Some(req.clone());
            s.answer = None;
        });
        let mut s = self.shared.lock();
        let answer = loop {
            if let Some(a) = s.answer.take() {
                break a;
            }
            if self.shared.cancel.load(Ordering::SeqCst) {
                break DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false };
            }
            s = self.shared.cond.wait(s).unwrap_or_else(PoisonError::into_inner);
        };
        s.decision = None;
        s.state = OpState::Running;
        s.version += 1;
        drop(s);
        self.shared.waker.wake();
        answer
    }

    fn progress(&mut self, ev: &ProgressEvent) {
        let wake = self.last_wake.elapsed() >= PROGRESS_WAKE;
        {
            let mut s = self.shared.lock();
            s.progress = ev.clone();
            if wake {
                s.version += 1;
            }
        }
        if wake {
            self.last_wake = Instant::now();
            self.shared.waker.wake();
        }
    }

    fn cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::SeqCst)
    }

    fn paused(&self) -> bool {
        self.shared.pause.load(Ordering::SeqCst)
    }

    fn wait_while_paused(&mut self) {
        self.shared.update(|s| s.state = OpState::Paused);
        let mut s = self.shared.lock();
        while self.shared.pause.load(Ordering::SeqCst) && !self.shared.cancel.load(Ordering::SeqCst) {
            s = self.shared.cond.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if !self.shared.cancel.load(Ordering::SeqCst) {
            s.state = OpState::Running;
        }
        s.version += 1;
        drop(s);
        self.shared.waker.wake();
    }
}

pub struct OpEntry {
    pub id: u64,
    kind: Kind,
    sources: Vec<PathBuf>,
    /// Copy out of archives: the entries to extract (`sources` then holds their containers).
    extract: Option<Vec<Location>>,
    job: Option<JobFn>,
    /// ZIP changes stay in the foreground (D-27).
    foreground_only: bool,
    dest: PathBuf,
    policy: CollisionPolicy,
    direct: bool,
    mode: Mode,
    lane: Lane,
    shared: Arc<Shared>,
    started: bool,
    reported_version: u64,
    thread: Option<JoinHandle<()>>,
}

impl OpEntry {
    fn state(&self) -> OpState {
        self.shared.lock().state
    }

    fn active(&self) -> bool {
        self.started && !self.state().is_terminal()
    }

    fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.sources.iter().chain(std::iter::once(&self.dest))
    }

    fn conflicts_with(&self, other: &OpEntry) -> bool {
        self.paths().any(|a| other.paths().any(|b| a.starts_with(b) || b.starts_with(a)))
    }

    fn to_json(&self) -> Value {
        let s = self.shared.lock();
        let path = |p: &PathBuf| Location::Local(filecraft_platform::path_to_raw(p)).to_json();
        json!({
            "id": self.id,
            "kind": match self.kind { Kind::Copy => "copy", Kind::Move => "move", Kind::Trash => "trash", Kind::Delete => "delete", Kind::Job(name) => name },
            "state": s.state.as_str(),
            "mode": self.mode.as_str(),
            "lane": match self.lane { Lane::Queue => "queue", Lane::Now => "now" },
            "paused": self.shared.pause.load(Ordering::SeqCst),
            "sources": self.sources.iter().map(path).collect::<Vec<_>>(),
            "dest": path(&self.dest),
            "direct": self.direct,
            "progress": s.progress.to_json(),
            "decision": s.decision.as_ref().map(DecisionRequest::to_json),
            "report": s.report.clone(),
        })
    }
}

pub struct Operations {
    entries: Vec<OpEntry>,
    next_id: u64,
    waker: WakerSlot,
    journal_dir: Option<PathBuf>,
    vfs: Arc<Vfs>,
    /// Restricted session (ADDON Access Policy): jobs never create symlinks.
    /// How operations reach the filesystem when they start (review P1, B11).
    pub(crate) scope: Arc<dyn filecraft_platform::Scope>,
}

fn not_found(id: u64) -> FcError {
    FcError::new(ErrorCode::NotFound, format!("no operation {id}"))
}

impl Operations {
    pub fn new(waker: WakerSlot, journal_dir: Option<PathBuf>, vfs: Arc<Vfs>) -> Operations {
        Operations { entries: Vec::new(), next_id: 1, waker, journal_dir, vfs, scope: Arc::new(filecraft_platform::HostScope) }
    }

    /// F5 out of archives: extract `entries`, then move into `dest` (see `extract::copy_out`).
    #[allow(clippy::too_many_arguments)]
    pub fn submit_extract(
        &mut self,
        entries: Vec<Location>,
        containers: Vec<PathBuf>,
        dest: PathBuf,
        policy: CollisionPolicy,
        mode: Mode,
        lane: Lane,
    ) -> u64 {
        self.push(Kind::Copy, containers, Some(entries), dest, policy, false, mode, lane)
    }

    /// A one-off job; `paths` are what it touches (for conflict checks). Foreground only.
    pub fn submit_job(&mut self, name: &'static str, paths: Vec<PathBuf>, dest: PathBuf, job: JobFn) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let shared = self.new_shared(id);
        self.entries.push(OpEntry {
            id,
            kind: Kind::Job(name),
            sources: paths,
            extract: None,
            job: Some(job),
            foreground_only: true,
            dest,
            policy: CollisionPolicy::Fail,
            direct: false,
            mode: Mode::Foreground,
            lane: Lane::Now,
            shared,
            started: false,
            reported_version: 0,
            thread: None,
        });
        self.schedule();
        id
    }

    fn new_shared(&self, id: u64) -> Arc<Shared> {
        Arc::new(Shared {
            status: Mutex::new(Status {
                state: OpState::Queued,
                progress: ProgressEvent { operation_id: id, done_bytes: 0, total_bytes: None, done_items: 0, total_items: None },
                decision: None,
                answer: None,
                report: None,
                version: 1,
            }),
            cond: Condvar::new(),
            cancel: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            waker: self.waker.clone(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn submit(&mut self, kind: Kind, sources: Vec<PathBuf>, dest: PathBuf, policy: CollisionPolicy, direct: bool, mode: Mode, lane: Lane) -> u64 {
        self.push(kind, sources, None, dest, policy, direct, mode, lane)
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        kind: Kind,
        sources: Vec<PathBuf>,
        extract: Option<Vec<Location>>,
        dest: PathBuf,
        policy: CollisionPolicy,
        direct: bool,
        mode: Mode,
        lane: Lane,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let shared = self.new_shared(id);
        self.entries.push(OpEntry {
            id,
            kind,
            sources,
            extract,
            job: None,
            foreground_only: false,
            dest,
            policy,
            direct,
            mode,
            lane,
            shared,
            started: false,
            reported_version: 0,
            thread: None,
        });
        self.schedule();
        id
    }

    fn get(&self, id: u64) -> Result<&OpEntry, FcError> {
        self.entries.iter().find(|e| e.id == id).ok_or_else(|| not_found(id))
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut OpEntry, FcError> {
        self.entries.iter_mut().find(|e| e.id == id).ok_or_else(|| not_found(id))
    }

    pub fn status(&self, id: u64) -> Result<Value, FcError> {
        Ok(self.get(id)?.to_json())
    }

    pub fn list(&self) -> Value {
        json!({"operations": self.entries.iter().map(OpEntry::to_json).collect::<Vec<_>>()})
    }

    /// Starts what may start now: the first eligible queued operation if the queue lane is
    /// free, and "now" operations, all within [`MAX_RUNNING`] and without path conflicts.
    pub fn schedule(&mut self) {
        loop {
            let running: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].active()).collect();
            if running.len() >= MAX_RUNNING {
                return;
            }
            let queue_busy = running.iter().any(|&i| self.entries[i].lane == Lane::Queue);
            let eligible = |e: &OpEntry| !e.started && !e.shared.pause.load(Ordering::SeqCst) && !e.state().is_terminal();
            let conflict = |e: &OpEntry| running.iter().any(|&i| self.entries[i].conflicts_with(e));
            let next_queued = self.entries.iter().position(|e| e.lane == Lane::Queue && eligible(e));
            let candidate = match next_queued {
                Some(i) if !queue_busy && !conflict(&self.entries[i]) => Some(i),
                _ => self.entries.iter().position(|e| e.lane == Lane::Now && eligible(e) && !conflict(e)),
            };
            let Some(i) = candidate else { return };
            self.start(i);
        }
    }

    fn start(&mut self, i: usize) {
        let e = &mut self.entries[i];
        e.started = true;
        e.shared.update(|s| s.state = OpState::Running);
        let (kind, sources, dest, policy, direct, shared) = (e.kind, e.sources.clone(), e.dest.clone(), e.policy, e.direct, e.shared.clone());
        let extract = e.extract.clone();
        let job = e.job.take();
        let vfs = self.vfs.clone();
        let journal = self.journal_dir.clone();
        let scope = self.scope.clone();
        let spawned = std::thread::Builder::new().name(format!("filecraft-op-{}", e.id)).spawn(move || {
            filecraft_ops::fault("queue.job_start");
            let mut ui = ThreadUi { shared: shared.clone(), last_wake: Instant::now() };
            let opts = CopyOptions { policy, journal_dir: journal.clone(), direct, scope: scope.clone(), ..CopyOptions::default() };
            let result = match kind {
                Kind::Job(_) => match job {
                    Some(job) => job(&mut ui),
                    None => Err(FcError::new(ErrorCode::InvalidTransition, "job already ran")),
                },
                Kind::Copy if extract.is_some() => {
                    crate::extract::copy_out(&vfs, extract.as_deref().unwrap_or_default(), &dest, &opts, &mut ui, None)
                }
                Kind::Copy => filecraft_ops::plan_copy_in(&*scope, &sources, &dest).map(|plan| filecraft_ops::run_copy(&plan, &opts, &mut ui)),
                Kind::Move => filecraft_ops::run_move(&sources, &dest, &opts, &mut ui),
                Kind::Trash => Ok(filecraft_ops::trash_in(&*scope, &sources, &dest, journal.as_deref())),
                Kind::Delete => Ok(filecraft_ops::delete_permanently_in(&*scope, &sources)),
            };
            shared.update(|s| match result {
                Ok(r) => {
                    s.state = r.state;
                    s.report = Some(json!({
                        "copied": r.copied,
                        "skipped": r.skipped,
                        "failed": crate::engine::failures_json(&r),
                    }));
                }
                Err(e) => {
                    s.state = OpState::Failed;
                    s.report = Some(json!({"error": e.to_json()}));
                }
            });
        });
        match spawned {
            Ok(h) => e.thread = Some(h),
            Err(err) => e.shared.update(|s| {
                s.state = OpState::Failed;
                s.report = Some(json!({"error": FcError::new(ErrorCode::Io, format!("worker: {err}")).to_json()}));
            }),
        }
    }

    /// Whether the end of an operation waits for [`Operations::events`].
    pub fn settling(&self) -> bool {
        self.entries.iter().any(|e| e.state().is_terminal() && e.shared.lock().version != e.reported_version)
    }

    /// Changed operations as events; `true` when one finished since the last call.
    pub fn events(&mut self) -> (Vec<Value>, bool) {
        let mut out = Vec::new();
        let mut finished = false;
        for e in &mut self.entries {
            let version = e.shared.lock().version;
            if version != e.reported_version {
                e.reported_version = version;
                let mut v = e.to_json();
                v["event"] = json!("operation");
                if e.state().is_terminal() {
                    finished = true;
                    if let Some(h) = e.thread.take() {
                        let _ = h.join();
                    }
                }
                out.push(v);
            }
        }
        (out, finished)
    }

    pub fn cancel(&mut self, id: u64) -> Result<(), FcError> {
        let e = self.get_mut(id)?;
        e.shared.cancel.store(true, Ordering::SeqCst);
        if !e.started && !e.state().is_terminal() {
            e.shared.update(|s| s.state = OpState::Cancelled);
        } else {
            e.shared.cond.notify_all();
        }
        self.schedule();
        Ok(())
    }

    pub fn set_paused(&mut self, id: u64, paused: bool) -> Result<(), FcError> {
        let e = self.get_mut(id)?;
        e.shared.pause.store(paused, Ordering::SeqCst);
        e.shared.update(|_| {});
        self.schedule();
        Ok(())
    }

    pub fn set_mode(&mut self, id: u64, mode: Mode) -> Result<(), FcError> {
        let e = self.get_mut(id)?;
        if e.foreground_only && mode == Mode::Background {
            return Err(FcError::new(ErrorCode::Unsupported, "this operation runs in the foreground only (D-27)"));
        }
        e.mode = mode;
        e.shared.update(|_| {});
        Ok(())
    }

    /// Moves a not-yet-started queued operation to `index` among the queued ones.
    pub fn reorder(&mut self, id: u64, index: usize) -> Result<(), FcError> {
        let queued: Vec<usize> = (0..self.entries.len()).filter(|&i| !self.entries[i].started && !self.entries[i].state().is_terminal()).collect();
        let from = self.entries.iter().position(|e| e.id == id).ok_or_else(|| not_found(id))?;
        if !queued.contains(&from) {
            return Err(FcError::new(ErrorCode::InvalidParams, "only waiting operations can be reordered"));
        }
        let to = *queued.get(index).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "index out of range"))?;
        let entry = self.entries.remove(from);
        let to = if to > from { to - 1 } else { to };
        self.entries.insert(to, entry);
        Ok(())
    }

    pub fn resolve(&mut self, id: u64, response: DecisionResponse) -> Result<(), FcError> {
        let e = self.get(id)?;
        let mut s = e.shared.lock();
        let req = s.decision.as_ref().ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the operation is not waiting for a decision"))?;
        if !req.accepts(&response) {
            return Err(FcError::new(ErrorCode::InvalidParams, "that answer is not one of the offered options"));
        }
        s.answer = Some(response);
        drop(s);
        e.shared.cond.notify_all();
        Ok(())
    }
}

impl Drop for Operations {
    fn drop(&mut self) {
        for e in &self.entries {
            e.shared.cancel.store(true, Ordering::SeqCst);
            e.shared.cond.notify_all();
        }
        for e in &mut self.entries {
            if let Some(h) = e.thread.take() {
                let _ = h.join();
            }
        }
    }
}
