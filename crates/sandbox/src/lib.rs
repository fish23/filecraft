//! SandboxFS (SPEC §5a, FC-SB-01–10): a persistent copy-on-write workspace over a base
//! directory. "Autonomy inside. Authority outside."
//!
//! - The base is only ever read, one directory handle at a time without following symlinks
//!   (FC-SB-09); unchanged entries are read live from it (FC-SB-02, not a snapshot).
//! - Changes live in the store (`$XDG_STATE_HOME/filecraft/sandboxes/<id>/`, outside the base):
//!   file contents as blobs, everything else as nodes of the index ([`model`]).
//! - Every change is durable in this order (§5a.2): data to `staging/` (fsync) → blob into
//!   `blobs/` (rename, fsync of the directory) → journal record with a CRC (fsync, the commit
//!   point) → index in memory → answer. Recovery replays the journal over the last compacted
//!   index; blobs without a record are orphans and go; a torn tail is cut after the last valid
//!   record; damage in the middle is RECOVERY_REQUIRED and nothing is deleted.
//! - One writer: an exclusive `flock` on `lock` (bound to the open file description like an OFD
//!   lock; the OS releases it when the process dies). Readers take no lock.

mod model;
mod record;
mod review;
mod vpath;

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, FileIdentity, RawPath, SandboxId};
use filecraft_platform::{DirHandle, FileStamp, io_error, kind_of_mode};
use model::{Model, Node};
use record::{Damage, hex, unhex};
pub use review::{Change, ChangeKind, CommitEnv, CommitReport, Conflict, Counts, DiffPage, Filter, Review, Validation};
use serde_json::{Map, Value, json};
pub use vpath::VPath;
use vpath::join_bytes;

/// Test-only crash point (`FILECRAFT_CRASH_AT=<point>` aborts the process there).
pub fn fault(point: &str) {
    #[cfg(feature = "fault-injection")]
    {
        race::run(point);
        if std::env::var("FILECRAFT_CRASH_AT").is_ok_and(|p| p == point) {
            std::process::abort();
        }
    }
    let _ = point;
}

/// Test-only hooks run at a crash point on the current thread (another process changing the
/// base at exactly that moment, SB-T09 TOCTOU).
#[cfg(feature = "fault-injection")]
pub mod race {
    use std::cell::RefCell;

    type Hook = (String, Box<dyn FnMut()>);

    thread_local! {
        static HOOKS: RefCell<Vec<Hook>> = const { RefCell::new(Vec::new()) };
    }

    /// Runs `hook` each time this thread passes `point`.
    pub fn set(point: &str, hook: impl FnMut() + 'static) {
        HOOKS.with(|h| h.borrow_mut().push((point.to_owned(), Box::new(hook))));
    }

    /// Removes all hooks of this thread.
    pub fn clear() {
        HOOKS.with(|h| h.borrow_mut().clear());
    }

    pub(crate) fn run(point: &str) {
        HOOKS.with(|h| {
            for (p, f) in h.borrow_mut().iter_mut() {
                if p == point {
                    f();
                }
            }
        });
    }
}

/// Default quota (D-18) and its minimum (§5a.5).
pub const DEFAULT_QUOTA: u64 = 2 << 30;
pub const MIN_QUOTA: u64 = 64 << 20;
/// Longest label in bytes (it is shown in review headers and lists).
pub const MAX_LABEL: usize = 128;

const META: &str = "sandbox.json";
const INDEX: &str = "index.json";
const LOCK: &str = "lock";
const JOURNAL_DIR: &str = "journal";
const JOURNAL: &str = "00000001.jsonl";
const BLOBS: &str = "blobs";
const STAGING: &str = "staging";
/// The plan and progress of a commit (§5a.6), next to the journal.
const COMMIT: &str = "commit.jsonl";
/// Prefix of a sandbox directory being removed (outside the ID namespace).
const REMOVING: &str = ".removing-";

/// Why a sandbox is opened: writing and review take the lock, reading does not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Purpose {
    Write,
    Read,
    Review,
}

/// Names of streamed writes in `staging/` (unique within the process; recovery empties it).
static STAGED_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn name(s: &str) -> RawPath {
    RawPath::from_bytes(s.as_bytes().to_vec())
}

fn blob_name(blob: u64) -> RawPath {
    name(&format!("{blob:016x}"))
}

fn err(code: ErrorCode, msg: impl Into<String>) -> FcError {
    FcError::new(code, msg)
}

fn now_ns() -> i128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i128::try_from(d.as_nanos()).unwrap_or(0))
}

/// §5a.3.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Active,
    Closed,
    Review,
    Committing,
    Committed,
    Discarded,
    RecoveryRequired,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Active => "active",
            State::Closed => "closed",
            State::Review => "review",
            State::Committing => "committing",
            State::Committed => "committed",
            State::Discarded => "discarded",
            State::RecoveryRequired => "recovery_required",
        }
    }

    fn parse(s: &str) -> Option<State> {
        [State::Active, State::Closed, State::Review, State::Committing, State::Committed, State::Discarded, State::RecoveryRequired]
            .into_iter()
            .find(|st| st.as_str() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The one writer (exclusive lock).
    Write,
    /// A consistent view of the confirmed changes; changes nothing, takes no lock.
    Read,
}

#[derive(Clone, Debug)]
pub struct CreateOptions {
    pub quota: u64,
    pub label: Option<String>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        CreateOptions { quota: DEFAULT_QUOTA, label: None }
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub id: SandboxId,
    pub label: Option<String>,
    pub base: RawPath,
    /// The identity of the base directory when the sandbox was created; whoever checks where the
    /// base lies opens it in its own way and compares this (a path can pass through a link).
    pub base_id: FileIdentity,
    pub state: State,
    /// Confirmed changes so far (monotonic).
    pub generation: u64,
    pub quota: u64,
    /// Bytes counted against the quota (§5a.5).
    pub used: u64,
    /// The agent that last declared itself while writing (FC-SB-11).
    pub agent: Option<Agent>,
}

/// Who an agent said it was (MCP `clientInfo`) and when it connected (FC-SB-11): declared by the
/// client, never verified, and shown as such.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub version: String,
    /// Milliseconds since 1970 (UTC).
    pub since_ms: u64,
}

impl Agent {
    /// The longest name or version kept (characters).
    pub const MAX_CHARS: usize = 64;

    /// Printable and bounded: control characters dropped, at most [`Agent::MAX_CHARS`] each.
    pub fn sanitize(s: &str) -> String {
        s.chars().filter(|c| !c.is_control()).take(Agent::MAX_CHARS).collect::<String>().trim().to_owned()
    }

    /// `name version`, as journal records carry it.
    pub fn label(&self) -> String {
        if self.version.is_empty() { self.name.clone() } else { format!("{} {}", self.name, self.version) }
    }

    fn to_json(&self) -> Value {
        json!({"name": self.name, "version": self.version, "since_ms": self.since_ms})
    }

    fn from_json(v: &Value) -> Option<Agent> {
        Some(Agent {
            name: Agent::sanitize(v.get("name")?.as_str()?),
            version: Agent::sanitize(v.get("version").and_then(Value::as_str).unwrap_or("")),
            since_ms: v.get("since_ms").and_then(Value::as_u64).unwrap_or(0),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WriteOptions {
    pub mode: u32,
    /// `None`: now.
    pub mtime_ns: Option<i128>,
    /// Replace an existing non-directory entry.
    pub replace: bool,
    /// The size when known in advance: reserved whole before writing (§5a.5).
    pub size_hint: Option<u64>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions { mode: 0o644, mtime_ns: None, replace: false, size_hint: None }
    }
}

/// Free space the disk under the store keeps beyond any write: max(`min_bytes`, `percent` of
/// the file system) (§5a.5, D-18: 1 GiB, 5 %).
#[derive(Clone, Copy, Debug)]
pub struct DiskReserve {
    pub min_bytes: u64,
    pub percent: u8,
}

impl Default for DiskReserve {
    fn default() -> Self {
        DiskReserve { min_bytes: 1 << 30, percent: 5 }
    }
}

struct Usage {
    limit: u64,
    used: u64,
    reserved: u64,
}

/// The quota of one sandbox, shared by everything writing into it (§5a.5): a write reserves
/// before it writes, and the reservation is settled against what the change really occupies or
/// released when the write fails. Reservations of concurrent writers are atomic.
#[derive(Clone)]
pub struct Quota(Arc<Mutex<Usage>>);

fn quota_exceeded(limit: u64, used: u64, needed: u64) -> FcError {
    err(ErrorCode::QuotaExceeded, format!("sandbox quota: {used} of {limit} bytes in use or reserved, {needed} more needed"))
        .with_details(json!({"quota": limit, "used": used, "needed": needed}))
}

impl Quota {
    fn new(limit: u64, used: u64) -> Quota {
        Quota(Arc::new(Mutex::new(Usage { limit, used, reserved: 0 })))
    }

    fn usage(&self) -> std::sync::MutexGuard<'_, Usage> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn limit(&self) -> u64 {
        self.usage().limit
    }

    /// Bytes the sandbox occupies (data, journal, index, metadata).
    pub fn used(&self) -> u64 {
        self.usage().used
    }

    /// Bytes reserved by writes in progress.
    pub fn reserved(&self) -> u64 {
        self.usage().reserved
    }

    /// Sets `bytes` aside, or `QuotaExceeded` with the numbers.
    pub fn reserve(&self, bytes: u64) -> Result<Reservation, FcError> {
        let mut u = self.usage();
        let taken = u.used + u.reserved;
        if taken.saturating_add(bytes) > u.limit {
            return Err(quota_exceeded(u.limit, taken, bytes));
        }
        u.reserved += bytes;
        Ok(Reservation { quota: self.clone(), amount: bytes })
    }

    fn set_used(&self, used: u64) {
        self.usage().used = used;
    }
}

/// Bytes set aside; released when dropped.
pub struct Reservation {
    quota: Quota,
    amount: u64,
}

impl Reservation {
    pub fn amount(&self) -> u64 {
        self.amount
    }

    /// Sets `more` bytes aside in addition (a stream going on), or `QuotaExceeded`.
    fn grow(&mut self, more: u64) -> Result<(), FcError> {
        let mut u = self.quota.usage();
        let taken = u.used + u.reserved;
        if taken.saturating_add(more) > u.limit {
            return Err(quota_exceeded(u.limit, taken, more));
        }
        u.reserved += more;
        self.amount += more;
        Ok(())
    }

    /// Ends the reservation and records the new usage in one step, so no other writer can slip
    /// between the release and the update.
    fn settle(mut self, used: u64) {
        let mut u = self.quota.usage();
        u.reserved = u.reserved.saturating_sub(self.amount);
        u.used = used;
        self.amount = 0;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.amount > 0 {
            let mut u = self.quota.usage();
            u.reserved = u.reserved.saturating_sub(self.amount);
        }
    }
}

/// What a change reserves beyond its data: the journal record, the index growing with it (an
/// upper estimate per path and ancestor) and block rounding.
fn overhead(paths: &[&VPath]) -> u64 {
    8192 + paths.iter().map(|p| (p.ancestors().len() as u64 + 1) * (2 * p.as_bytes().len() as u64 + 160)).sum::<u64>()
}

/// Streams reserve in blocks of this size (§5a.5).
const STREAM_BLOCK: u64 = 4 << 20;

fn round_up(n: u64) -> u64 {
    n.div_ceil(4096) * 4096
}

/// The disk under `dir` keeps its reserve after `need` more bytes, or `InsufficientSpace` with
/// the numbers (§5a.5).
fn disk_check(dir: &DirHandle, reserve: DiskReserve, need: u64) -> Result<(), FcError> {
    let (free, total) = dir.fs_space()?;
    let keep = reserve.min_bytes.max(u64::try_from(u128::from(total) * u128::from(reserve.percent) / 100).unwrap_or(u64::MAX));
    if free < keep.saturating_add(need) {
        return Err(err(ErrorCode::InsufficientSpace, format!("the disk keeps {keep} bytes free; {need} more needed, {free} free"))
            .with_details(json!({"needed": need, "free": free, "reserve": keep})));
    }
    Ok(())
}

/// Bytes every file below `dir` occupies (max of size and allocated blocks).
fn measure(dir: &DirHandle) -> Result<u64, FcError> {
    let mut total = 0;
    for e in dir.list()? {
        total += if e.kind == EntryKind::Dir { measure(&dir.open_dir_nofollow(&e.name)?)? } else { dir.allocated(&e.name).unwrap_or(0) };
    }
    Ok(total)
}

/// `sandbox.json`: configuration and state, written atomically.
#[derive(Clone, Debug)]
struct Meta {
    id: SandboxId,
    label: Option<String>,
    base: RawPath,
    base_id: FileIdentity,
    quota: u64,
    state: State,
    created_ns: i128,
    /// The agent that last declared itself (FC-SB-11); absent in older sandboxes.
    agent: Option<Agent>,
}

impl Meta {
    fn to_json(&self) -> Value {
        json!({
            "schema": 1,
            "id": self.id.as_hex(),
            "label": self.label,
            "base_hex": hex(self.base.as_bytes()),
            "base_dev": self.base_id.dev,
            "base_ino": self.base_id.ino,
            "quota": self.quota,
            "state": self.state.as_str(),
            "created_ns": i64::try_from(self.created_ns).unwrap_or(0),
            "agent": self.agent.as_ref().map(Agent::to_json),
        })
    }

    fn from_json(v: &Value) -> Option<Meta> {
        if v.get("schema")?.as_u64()? != 1 {
            return None;
        }
        Some(Meta {
            id: SandboxId::parse(v.get("id")?.as_str()?)?,
            label: v.get("label").and_then(Value::as_str).map(str::to_owned),
            base: RawPath::from_bytes(unhex(v.get("base_hex")?.as_str()?)?),
            base_id: FileIdentity { dev: v.get("base_dev")?.as_u64()?, ino: v.get("base_ino")?.as_u64()? },
            quota: v.get("quota")?.as_u64()?,
            state: State::parse(v.get("state")?.as_str()?)?,
            created_ns: i128::from(v.get("created_ns")?.as_i64()?),
            agent: v.get("agent").and_then(Agent::from_json),
        })
    }

    fn info(&self, generation: u64, used: u64) -> Info {
        Info {
            id: self.id,
            label: self.label.clone(),
            base: self.base.clone(),
            base_id: self.base_id,
            state: self.state,
            generation,
            quota: self.quota,
            used,
            agent: self.agent.clone(),
        }
    }
}

/// Writes `name` in `dir` atomically: a staging name, fsync, rename over, fsync of the directory.
fn write_atomic(dir: &DirHandle, file: &str, bytes: &[u8], point: &str) -> Result<(), FcError> {
    let tmp = name(&format!(".{file}.tmp"));
    let _ = dir.unlink(&tmp);
    let mut f = dir.create_file(&tmp, 0o600)?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| io_error(&e, "write"))?;
    drop(f);
    fault(point);
    dir.rename(&tmp, dir, &name(file), true)?;
    dir.sync()
}

/// The whole content of `file` in `dir`; `None` when there is no such file.
fn read_all(dir: &DirHandle, file: &str) -> Result<Option<Vec<u8>>, FcError> {
    let mut f = match dir.open_file(&name(file)) {
        Ok(f) => f,
        Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    f.read_to_end(&mut out).map_err(|e| io_error(&e, "read"))?;
    Ok(Some(out))
}

fn read_meta(dir: &DirHandle) -> Result<Meta, FcError> {
    let bytes = read_all(dir, META)?.ok_or_else(|| err(ErrorCode::NotFound, "no such sandbox"))?;
    serde_json::from_slice(&bytes).ok().as_ref().and_then(Meta::from_json).ok_or_else(|| err(ErrorCode::Io, "sandbox.json is damaged"))
}

fn write_meta(dir: &DirHandle, meta: &Meta) -> Result<(), FcError> {
    let mut bytes = serde_json::to_vec_pretty(&meta.to_json()).map_err(|e| err(ErrorCode::Io, e.to_string()))?;
    bytes.push(b'\n');
    write_atomic(dir, META, &bytes, "sandbox.meta_staged")
}

/// 128 random bits from the kernel.
fn random_id() -> Result<SandboxId, FcError> {
    let mut b = [0u8; 16];
    // fs-audit: allow (kernel randomness device, not user data)
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| io_error(&e, "random"))?;
    Ok(SandboxId::from_bytes(b))
}

/// Whether one of two absolute, canonical paths is the other or below it.
fn nested(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Where the sandboxes live; each is a directory named by its ID.
pub struct Store {
    path: PathBuf,
    dir: DirHandle,
    reserve: DiskReserve,
}

impl Store {
    /// Opens (creating, mode 0700) the store directory.
    pub fn open(dir: &Path) -> Result<Store, FcError> {
        if !filecraft_platform::capabilities().case_sensitive {
            // The overlay compares names by their bytes; where `A` and `a` are one file it could
            // overwrite an original without a conflict (docs/PORT-WIN-MAC.md, R7).
            return Err(err(ErrorCode::UnsupportedContext, "sandboxes are not available on this system yet"));
        }
        let path =
            if dir.is_absolute() { dir.to_path_buf() } else { std::env::current_dir().map_err(|e| io_error(&e, "current directory"))?.join(dir) };
        // fs-audit: allow (the store: internal service at a fixed location, outside any base)
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&path).map_err(|e| io_error(&e, "create the sandbox store"))?;
        let handle = DirHandle::open(&filecraft_platform::path_to_raw(&path))?;
        Ok(Store { path, dir: handle, reserve: DiskReserve::default() })
    }

    /// `$XDG_STATE_HOME/filecraft/sandboxes` (D-18), else `~/.local/state/filecraft/sandboxes`.
    pub fn default_dir() -> Option<PathBuf> {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
        Some(state.join("filecraft/sandboxes"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Changes the free-space reserve of the disk (tests, a future setting).
    pub fn with_disk_reserve(mut self, reserve: DiskReserve) -> Store {
        self.reserve = reserve;
        self
    }

    /// Creates a sandbox over the directory `base` and opens it for writing (ACTIVE).
    pub fn create(&self, base: &RawPath, opts: &CreateOptions) -> Result<Sandbox, FcError> {
        if opts.quota < MIN_QUOTA {
            return Err(err(ErrorCode::InvalidParams, format!("quota below the minimum of {MIN_QUOTA} bytes")));
        }
        if let Some(l) = &opts.label
            && (l.is_empty() || l.len() > MAX_LABEL || l.chars().any(char::is_control))
        {
            return Err(err(ErrorCode::InvalidParams, format!("label: 1–{MAX_LABEL} bytes without control characters")));
        }
        let base_dir = DirHandle::open(base)?;
        let base_id = base_dir.identity()?;
        // fs-audit: allow (containment check of two user-chosen locations, read only)
        let canon = |p: &Path| std::fs::canonicalize(p).map_err(|e| io_error(&e, "resolve path"));
        let (base_c, store_c) = (canon(&filecraft_platform::raw_to_path(base))?, canon(&self.path)?);
        if nested(&base_c, &store_c) {
            return Err(err(ErrorCode::PolicyDenied, "the sandbox store and the base must not contain each other"));
        }
        let id = random_id()?;
        let hexid = name(&id.as_hex());
        self.dir.create_dir(&hexid, 0o700)?;
        let dir = self.dir.open_dir_nofollow(&hexid)?;
        for d in [JOURNAL_DIR, BLOBS, STAGING] {
            dir.create_dir(&name(d), 0o700)?;
        }
        let journal_dir = dir.open_dir_nofollow(&name(JOURNAL_DIR))?;
        let journal = journal_dir.open_append(&name(JOURNAL), 0o600)?;
        journal_dir.sync()?;
        let lock = lock_file(&dir)?;
        let meta = Meta {
            id,
            label: opts.label.clone(),
            base: base.clone(),
            base_id,
            quota: opts.quota,
            state: State::Active,
            created_ns: now_ns(),
            agent: None,
        };
        write_meta(&dir, &meta)?;
        self.dir.sync()?;
        Sandbox::assemble(meta, Mode::Write, dir, base_dir, Model::default(), Some(journal), 0, Some(lock), self.reserve)
    }

    fn sandbox_dir(&self, id: SandboxId) -> Result<DirHandle, FcError> {
        self.dir
            .open_dir_nofollow(&name(&id.as_hex()))
            .map_err(|e| if e.code == ErrorCode::NotFound { err(ErrorCode::NotFound, "no such sandbox") } else { e })
    }

    /// Opens a sandbox: for writing (the one writer; recovers after a crash) or for reading.
    pub fn open_sandbox(&self, id: SandboxId, mode: Mode) -> Result<Sandbox, FcError> {
        self.open_for(id, if mode == Mode::Write { Purpose::Write } else { Purpose::Read })
    }

    /// Opens a sandbox for a purpose. Writing and review take the exclusive lock (so a state
    /// left by a process that died — ACTIVE, REVIEW, COMMITTING — is stale), replay the journal
    /// and clean up; a crash in COMMITTING becomes RECOVERY_REQUIRED (§5a.3).
    pub(crate) fn open_for(&self, id: SandboxId, purpose: Purpose) -> Result<Sandbox, FcError> {
        let dir = self.sandbox_dir(id)?;
        let mut meta = read_meta(&dir)?;
        match meta.state {
            State::RecoveryRequired => {
                let hint = if read_all(&dir, COMMIT)?.is_some() { " (an interrupted commit: operation.recover)" } else { "" };
                return Err(err(ErrorCode::RecoveryRequired, format!("the sandbox needs recovery before it is used{hint}")));
            }
            State::Committed | State::Discarded => return Err(err(ErrorCode::InvalidTransition, format!("the sandbox is {}", meta.state.as_str()))),
            _ => {}
        }
        let base = DirHandle::open(&meta.base).map_err(|e| err(ErrorCode::PolicyDenied, format!("the base directory is gone: {}", e.message)))?;
        if base.identity()? != meta.base_id {
            return Err(err(ErrorCode::PolicyDenied, "the base directory was replaced by another one; not opened"));
        }
        let locked = purpose != Purpose::Read;
        let lock = if locked { Some(lock_file(&dir)?) } else { None };
        if locked && meta.state == State::Committing {
            // The lock is ours, so whoever was committing died: COMMITTING → RECOVERY_REQUIRED.
            meta.state = State::RecoveryRequired;
            write_meta(&dir, &meta)?;
            return Err(err(ErrorCode::RecoveryRequired, "an interrupted commit needs recovery first (operation.recover)"));
        }
        let journal_dir = dir.open_dir_nofollow(&name(JOURNAL_DIR))?;
        let bytes = read_all(&journal_dir, JOURNAL)?.unwrap_or_default();
        let scan = record::scan(&bytes);
        let recovery = |dir: &DirHandle, meta: &mut Meta, why: &str| -> FcError {
            if locked {
                meta.state = State::RecoveryRequired;
                let _ = write_meta(dir, meta);
            }
            err(ErrorCode::RecoveryRequired, format!("the sandbox journal is damaged ({why}); nothing was changed or deleted"))
        };
        if scan.damage == Damage::Middle {
            return Err(recovery(&dir, &mut meta, "a damaged record before intact ones"));
        }
        let last = scan.records.len() as u64;
        let mut model = read_all(&dir, INDEX)?
            .and_then(|b| record::decode(b.strip_suffix(b"\n").unwrap_or(&b)))
            .and_then(|v| Model::from_json(&v))
            .filter(|m| m.generation <= last)
            .unwrap_or_default();
        for r in &scan.records[usize::try_from(model.generation).unwrap_or(usize::MAX).min(scan.records.len())..] {
            if let Err(why) = model.apply(r) {
                return Err(recovery(&dir, &mut meta, &why));
            }
        }
        let journal = if locked {
            let j = journal_dir.open_append(&name(JOURNAL), 0o600)?;
            if scan.damage == Damage::Tail {
                j.set_len(scan.valid_len).and_then(|()| j.sync_all()).map_err(|e| io_error(&e, "cut the torn journal tail"))?;
            }
            Some(j)
        } else {
            None
        };
        let journal_len = scan.valid_len;
        if locked {
            clean(&dir, &model)?;
            // A plan without COMMITTING is a commit that never began.
            match dir.unlink(&name(COMMIT)) {
                Ok(()) => dir.sync()?,
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e),
            }
            meta.state = if purpose == Purpose::Write { State::Active } else { State::Review };
            write_meta(&dir, &meta)?;
        }
        let mode = if purpose == Purpose::Write { Mode::Write } else { Mode::Read };
        Sandbox::assemble(meta, mode, dir, base, model, journal, journal_len, lock, self.reserve)
    }

    /// Configuration and state without opening (no lock; the generation of the journal as it is).
    pub fn info(&self, id: SandboxId) -> Result<Info, FcError> {
        let dir = self.sandbox_dir(id)?;
        let meta = read_meta(&dir)?;
        let journal_dir = dir.open_dir_nofollow(&name(JOURNAL_DIR))?;
        let bytes = read_all(&journal_dir, JOURNAL)?.unwrap_or_default();
        Ok(meta.info(record::scan(&bytes).records.len() as u64, measure(&dir)?))
    }

    /// Every sandbox of the store (other entries are ignored).
    pub fn list(&self) -> Result<Vec<Info>, FcError> {
        let mut out = Vec::new();
        for e in self.dir.list()? {
            if e.kind != EntryKind::Dir {
                continue;
            }
            let Some(id) = e.name.to_str().and_then(SandboxId::parse) else { continue };
            if let Ok(info) = self.info(id) {
                out.push(info);
            }
        }
        out.sort_by_key(|i| i.id);
        Ok(out)
    }

    /// Deletes what is left of a committed or discarded sandbox (§5a.3: the only edge out of
    /// COMMITTED/DISCARDED); never the base. `busy` while someone holds the sandbox. The
    /// directory is first renamed out of the ID namespace, so a crash halfway leaves nothing
    /// that looks like a sandbox; such leftovers are swept by the next removal.
    pub fn remove(&self, id: SandboxId) -> Result<(), FcError> {
        let dir = self.sandbox_dir(id)?;
        let lock = lock_file(&dir)?;
        let meta = read_meta(&dir)?;
        if !matches!(meta.state, State::Committed | State::Discarded) {
            return Err(err(
                ErrorCode::InvalidTransition,
                format!("the sandbox is {}; only a committed or discarded sandbox is removed", meta.state.as_str()),
            ));
        }
        let gone = name(&format!("{REMOVING}{}", id.as_hex()));
        self.dir.rename(&name(&id.as_hex()), &self.dir, &gone, false)?;
        self.dir.sync()?;
        drop(lock);
        for e in self.dir.list()? {
            if e.name.as_bytes().starts_with(REMOVING.as_bytes()) {
                self.dir.remove_tree(&e.name)?;
            }
        }
        self.dir.sync()
    }
}

/// The writer lock. Released explicitly on drop: `flock` belongs to the open file description,
/// and a process forked meanwhile (any spawn in this process) holds a copy of the descriptor
/// until it `exec`s, so merely closing ours could leave the lock held for a moment.
struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Opens (creating) the lock file and takes the exclusive writer lock without waiting.
fn lock_file(dir: &DirHandle) -> Result<WriterLock, FcError> {
    match dir.create_file(&name(LOCK), 0o600) {
        Ok(_) => {}
        Err(e) if e.code == ErrorCode::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let f = dir.open_file(&name(LOCK))?;
    match f.try_lock() {
        Ok(()) => Ok(WriterLock(f)),
        Err(std::fs::TryLockError::WouldBlock) => Err(err(ErrorCode::Busy, "the sandbox already has a writer")),
        Err(std::fs::TryLockError::Error(e)) => Err(io_error(&e, "lock the sandbox")),
    }
}

/// After recovery: nothing staged survives, and blobs without a node are orphans.
fn clean(dir: &DirHandle, model: &Model) -> Result<(), FcError> {
    let staging = dir.open_dir_nofollow(&name(STAGING))?;
    for e in staging.list()? {
        staging.remove_tree(&e.name)?;
    }
    let blobs = dir.open_dir_nofollow(&name(BLOBS))?;
    let live = model.blobs();
    let mut removed = false;
    for e in blobs.list()? {
        let id = e.name.to_str().filter(|s| s.len() == 16).and_then(|s| u64::from_str_radix(s, 16).ok());
        if id.is_none_or(|id| !live.contains(&id)) {
            blobs.remove_tree(&e.name)?;
            removed = true;
        }
    }
    if removed {
        blobs.sync()?;
    }
    Ok(())
}

/// What a sandbox path is, as far as the nodes and the base tell.
enum Res {
    Missing,
    /// `base`: the base directory showing through; `made`: mode and time of one made here.
    Dir {
        base: Option<Vec<u8>>,
        made: Option<(u32, i128)>,
    },
    File {
        blob: u64,
        size: u64,
        mode: u32,
        mtime_ns: i128,
    },
    /// A base entry that is not a directory.
    Base {
        from: Vec<u8>,
        kind: EntryKind,
    },
}

/// The base, read one handle at a time below its root, never through a symlink.
struct BaseFs {
    root: DirHandle,
}

fn split_base(path: &[u8]) -> Option<(&[u8], &[u8])> {
    if path.is_empty() {
        return None;
    }
    Some(match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&path[..0], path),
    })
}

impl BaseFs {
    fn dir(&self, path: &[u8]) -> Result<DirHandle, FcError> {
        let mut cur = self.root.try_clone()?;
        for c in path.split(|&b| b == b'/').filter(|c| !c.is_empty()) {
            cur = cur.open_dir_nofollow(&RawPath::from_bytes(c.to_vec()))?;
        }
        Ok(cur)
    }

    /// The parent directory of a base entry and its name.
    fn parent(&self, path: &[u8]) -> Result<(DirHandle, RawPath), FcError> {
        let (parent, n) = split_base(path).ok_or_else(|| err(ErrorCode::InvalidParams, "the base root has no parent"))?;
        Ok((self.dir(parent)?, RawPath::from_bytes(n.to_vec())))
    }

    /// `lstat` of a base entry; `None` when it (or a directory on the way) does not exist.
    fn stamp(&self, path: &[u8]) -> Result<Option<FileStamp>, FcError> {
        match self.parent(path) {
            Ok((dir, n)) => dir.stamp(&n),
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn entry(&self, path: &[u8]) -> Result<Entry, FcError> {
        let (dir, n) = self.parent(path)?;
        dir.entry(&n)
    }
}

fn fingerprint(st: &FileStamp) -> Value {
    json!({
        "dev": st.dev,
        "ino": st.ino,
        "kind": kind_of_mode(st.mode).as_str(),
        "size": st.size,
        "mtime": i64::try_from(st.mtime_ns).unwrap_or(0),
        "ctime": i64::try_from(st.ctime_ns).unwrap_or(0),
        "mode": st.mode & 0o7777,
    })
}

fn strip(mut e: Entry, n: &[u8]) -> Entry {
    e.name = RawPath::from_bytes(n.to_vec());
    e.identity = None;
    e
}

fn synthetic_dir(n: &[u8], made: Option<(u32, i128)>) -> Entry {
    Entry {
        name: RawPath::from_bytes(n.to_vec()),
        kind: EntryKind::Dir,
        size: Field::Unknown,
        modified_ns: made.map_or(Field::Unknown, |(_, t)| Field::Known(t)),
        mode: made.map_or(Field::Unknown, |(m, _)| Field::Known(m)),
        identity: None,
    }
}

/// An open sandbox: the writer, or a reader.
pub struct Sandbox {
    meta: Meta,
    mode: Mode,
    dir: DirHandle,
    blobs: DirHandle,
    staging: DirHandle,
    base: BaseFs,
    model: Model,
    journal: Option<File>,
    journal_len: u64,
    /// Held for the writer's lifetime; dropping it releases the lock.
    _lock: Option<WriterLock>,
    quota: Quota,
    reserve: DiskReserve,
    /// What the files other than the compacted index occupy (measured at open, then kept).
    files_bytes: u64,
    /// What the compacted index occupies on disk.
    index_disk: u64,
    /// The agent of this writer's connection, carried by each journal record (FC-SB-11).
    agent: Option<String>,
}

impl Sandbox {
    #[allow(clippy::too_many_arguments)]
    fn assemble(
        meta: Meta,
        mode: Mode,
        dir: DirHandle,
        base: DirHandle,
        model: Model,
        journal: Option<File>,
        journal_len: u64,
        lock: Option<WriterLock>,
        reserve: DiskReserve,
    ) -> Result<Sandbox, FcError> {
        let blobs = dir.open_dir_nofollow(&name(BLOBS))?;
        let staging = dir.open_dir_nofollow(&name(STAGING))?;
        let all = measure(&dir)?;
        let index_disk = dir.allocated(&name(INDEX)).unwrap_or(0);
        let quota = Quota::new(meta.quota, 0);
        let sb = Sandbox {
            meta,
            mode,
            dir,
            blobs,
            staging,
            base: BaseFs { root: base },
            model,
            journal,
            journal_len,
            _lock: lock,
            quota,
            reserve,
            files_bytes: all.saturating_sub(index_disk),
            index_disk,
            agent: None,
        };
        sb.quota.set_used(sb.usage());
        Ok(sb)
    }

    /// Everything counted against the quota: the files, and the index as compacted or as it
    /// will be (the larger).
    fn usage(&self) -> u64 {
        self.files_bytes + self.index_disk.max(round_up(self.model.est_bytes))
    }

    pub fn id(&self) -> SandboxId {
        self.meta.id
    }

    pub fn info(&self) -> Info {
        self.meta.info(self.model.generation, self.quota.used())
    }

    pub fn generation(&self) -> u64 {
        self.model.generation
    }

    /// The writer's client declares who it is (MCP `clientInfo`, FC-SB-11): kept in
    /// `sandbox.json` with the time, and carried by every later journal record of this writer.
    /// Sanitised and bounded; an empty name declares nothing.
    pub fn declare_agent(&mut self, name: &str, version: &str) -> Result<(), FcError> {
        if self.journal.is_none() {
            return Err(err(ErrorCode::PolicyDenied, "the sandbox is open for reading only"));
        }
        let name = Agent::sanitize(name);
        if name.is_empty() {
            return Ok(());
        }
        let since_ms = u64::try_from(now_ns() / 1_000_000).unwrap_or(0);
        let agent = Agent { name, version: Agent::sanitize(version), since_ms };
        let mut meta = self.meta.clone();
        meta.agent = Some(agent.clone());
        write_meta(&self.dir, &meta)?;
        self.meta = meta;
        self.agent = Some(agent.label());
        Ok(())
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The quota, for reservations by concurrent writers.
    pub fn quota(&self) -> Quota {
        self.quota.clone()
    }

    /// The disk under the store keeps its reserve after `need` more bytes, or
    /// `InsufficientSpace` with the numbers (§5a.5).
    fn disk_check(&self, need: u64) -> Result<(), FcError> {
        disk_check(&self.dir, self.reserve, need)
    }

    /// Reserves for a change that writes no data.
    fn reserve_for(&self, paths: &[&VPath]) -> Result<Reservation, FcError> {
        let need = overhead(paths);
        self.disk_check(need)?;
        self.quota.reserve(need)
    }

    // --- reading ------------------------------------------------------------------------------

    fn base_res(&self, from: &[u8]) -> Result<Res, FcError> {
        Ok(match self.base.stamp(from)? {
            None => Res::Missing,
            Some(st) => match kind_of_mode(st.mode) {
                EntryKind::Dir => Res::Dir { base: Some(from.to_vec()), made: None },
                kind => Res::Base { from: from.to_vec(), kind },
            },
        })
    }

    fn node_res(&self, n: &Node) -> Result<Res, FcError> {
        Ok(match n {
            Node::Gone => Res::Missing,
            Node::Dir { from, mode, mtime_ns } => Res::Dir { base: from.clone(), made: from.is_none().then_some((*mode, *mtime_ns)) },
            Node::File { blob, size, mode, mtime_ns } => Res::File { blob: *blob, size: *size, mode: *mode, mtime_ns: *mtime_ns },
            Node::Base { from } => self.base_res(from)?,
        })
    }

    /// Resolves a path. A missing last component is `Ok(Missing)`; on the way, a missing
    /// directory is `NotFound`, a file `NotADirectory` and a symlink `PolicyDenied`.
    fn resolve(&self, p: &VPath) -> Result<Res, FcError> {
        let mut cur = Res::Dir { base: Some(Vec::new()), made: None };
        let mut at = VPath::root();
        for c in p.components() {
            let base = match &cur {
                Res::Dir { base, .. } => base.clone(),
                Res::Missing => return Err(err(ErrorCode::NotFound, "no such directory in the sandbox")),
                Res::Base { kind: EntryKind::Symlink, .. } => return Err(err(ErrorCode::PolicyDenied, "symbolic link is not followed")),
                _ => return Err(err(ErrorCode::NotADirectory, "not a directory")),
            };
            at = VPath::parse(&join_bytes(at.as_bytes(), c))?;
            cur = match self.model.node(&at) {
                Some(n) => self.node_res(n)?,
                None => match base {
                    Some(b) => self.base_res(&join_bytes(&b, c))?,
                    None => Res::Missing,
                },
            };
        }
        Ok(cur)
    }

    fn entry_of(&self, n: &[u8], res: &Res) -> Result<Option<Entry>, FcError> {
        Ok(Some(match res {
            Res::Missing => return Ok(None),
            Res::File { size, mode, mtime_ns, .. } => Entry {
                name: RawPath::from_bytes(n.to_vec()),
                kind: EntryKind::File,
                size: Field::Known(*size),
                modified_ns: Field::Known(*mtime_ns),
                mode: Field::Known(*mode),
                identity: None,
            },
            Res::Dir { made: Some(m), .. } => synthetic_dir(n, Some(*m)),
            Res::Dir { base: Some(b), .. } if !b.is_empty() => match self.base.entry(b) {
                Ok(e) => strip(e, n),
                Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => synthetic_dir(n, None),
                Err(e) => return Err(e),
            },
            Res::Dir { .. } => synthetic_dir(n, None),
            Res::Base { from, .. } => match self.base.entry(from) {
                Ok(e) => strip(e, n),
                Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => return Ok(None),
                Err(e) => return Err(e),
            },
        }))
    }

    /// Lists a directory of the sandbox: the base entries showing through, minus what changed,
    /// plus the overlay. No host identities.
    pub fn list(&self, dir: &VPath) -> Result<Vec<Entry>, FcError> {
        let base = match self.resolve(dir)? {
            Res::Dir { base, .. } => base,
            Res::Missing => return Err(err(ErrorCode::NotFound, "no such directory in the sandbox")),
            Res::Base { kind: EntryKind::Symlink, .. } => return Err(err(ErrorCode::PolicyDenied, "symbolic link is not followed")),
            _ => return Err(err(ErrorCode::NotADirectory, "not a directory")),
        };
        let mut out = Vec::new();
        if let Some(b) = base {
            let listed = match self.base.dir(&b) {
                Ok(h) => h.list()?,
                Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => Vec::new(),
                Err(e) => return Err(e),
            };
            for e in listed {
                if !self.model.nodes.contains_key(&join_bytes(dir.as_bytes(), e.name.as_bytes())) {
                    let n = e.name.as_bytes().to_vec();
                    out.push(strip(e, &n));
                }
            }
        }
        let mut prefix = dir.as_bytes().to_vec();
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        for (k, node) in self.model.nodes.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)) {
            let n = &k[prefix.len()..];
            if n.contains(&b'/') {
                continue;
            }
            if let Some(e) = self.entry_of(n, &self.node_res(node)?)? {
                out.push(e);
            }
        }
        Ok(out)
    }

    /// One entry (`lstat` semantics: a symlink is reported, not followed).
    pub fn stat(&self, path: &VPath) -> Result<Entry, FcError> {
        let n = path.split().map_or(&b""[..], |(_, n)| n);
        let res = self.resolve(path)?;
        self.entry_of(n, &res)?.ok_or_else(|| err(ErrorCode::NotFound, "no such entry in the sandbox"))
    }

    /// Opens a regular file for reading: an overlay blob, or the base file (never through a
    /// symlink; FIFOs, sockets and devices are refused at once).
    pub fn open_read(&self, path: &VPath) -> Result<File, FcError> {
        match self.resolve(path)? {
            Res::File { blob, .. } => self.blobs.open_file(&blob_name(blob)),
            Res::Base { from, .. } => {
                let (dir, n) = self.base.parent(&from)?;
                dir.open_file(&n)
            }
            Res::Dir { .. } => Err(err(ErrorCode::InvalidParams, "a directory is not a file")),
            Res::Missing => Err(err(ErrorCode::NotFound, "no such file in the sandbox")),
        }
    }

    // --- changing -----------------------------------------------------------------------------

    fn writable(&self) -> Result<(), FcError> {
        match self.mode {
            Mode::Write => Ok(()),
            Mode::Read => Err(err(ErrorCode::PolicyDenied, "the sandbox is open for reading only")),
        }
    }

    fn require_dir(&self, p: &VPath) -> Result<(), FcError> {
        match self.resolve(p)? {
            Res::Dir { .. } => Ok(()),
            Res::Missing => Err(err(ErrorCode::NotFound, "no such directory in the sandbox")),
            Res::Base { kind: EntryKind::Symlink, .. } => Err(err(ErrorCode::PolicyDenied, "symbolic link is not followed")),
            _ => Err(err(ErrorCode::NotADirectory, "not a directory")),
        }
    }

    /// Fingerprints of the base entries a change touches first (O-SB-03): `paths` themselves
    /// and their ancestors that have no node yet.
    fn fingerprints(&self, paths: &[&VPath]) -> Result<Map<String, Value>, FcError> {
        let mut out = Map::new();
        for p in paths {
            let mut chain = p.ancestors();
            chain.push((*p).clone());
            for a in chain {
                // Only places that still show the base: no node, or a base entry under a new name.
                if !matches!(self.model.node(&a), None | Some(Node::Base { .. })) {
                    continue;
                }
                let Some(bp) = self.model.base_path_of(&a) else { continue };
                if bp.is_empty() || self.model.fingerprints.contains_key(&bp) || out.contains_key(&hex(&bp)) {
                    continue;
                }
                if let Some(st) = self.base.stamp(&bp)? {
                    out.insert(hex(&bp), fingerprint(&st));
                }
            }
        }
        Ok(out)
    }

    /// Makes a record durable (the commit point), then applies it, frees superseded blobs and
    /// settles the reservation against what the change occupies.
    fn commit(&mut self, mut rec: Value, res: Reservation, blob_bytes: u64) -> Result<(), FcError> {
        let g = self.model.generation + 1;
        rec["g"] = json!(g);
        rec["t"] = json!(i64::try_from(now_ns()).unwrap_or(0));
        if let Some(a) = &self.agent {
            rec["agent"] = json!(a);
        }
        let line = record::encode(&rec);
        let journal = self.journal.as_mut().ok_or_else(|| err(ErrorCode::PolicyDenied, "the sandbox is open for reading only"))?;
        if let Err(e) = journal.write_all(&line).and_then(|()| journal.sync_data()) {
            let _ = journal.set_len(self.journal_len);
            return Err(io_error(&e, "write the sandbox journal"));
        }
        let journal_before = round_up(self.journal_len);
        self.journal_len += line.len() as u64;
        fault("sandbox.journaled");
        let freed = self.model.apply(&rec).map_err(|why| err(ErrorCode::Io, format!("journal record not applicable: {why}")))?;
        let mut freed_bytes = 0;
        for b in freed {
            freed_bytes += self.blobs.allocated(&blob_name(b)).unwrap_or(0);
            let _ = self.blobs.unlink(&blob_name(b));
        }
        let journal_now =
            self.dir.open_dir_nofollow(&name(JOURNAL_DIR)).and_then(|d| d.allocated(&name(JOURNAL))).unwrap_or(round_up(self.journal_len));
        self.files_bytes = (self.files_bytes + blob_bytes + journal_now.max(round_up(self.journal_len))).saturating_sub(journal_before + freed_bytes);
        res.settle(self.usage());
        Ok(())
    }

    /// Writes a whole file (new, or replacing a non-directory with `replace`): a streamed write
    /// fed from `data` and committed at once.
    pub fn write_file(&mut self, path: &VPath, data: &mut dyn Read, opts: &WriteOptions) -> Result<(), FcError> {
        let mut staged = self.begin_write(path, opts)?;
        if let Err(e) = std::io::copy(data, &mut staged) {
            return Err(staged.error.take().unwrap_or_else(|| io_error(&e, "write into the sandbox")));
        }
        self.commit_write(staged).map(|_| ())
    }

    /// Whether `path` may receive a file now: its parent is a directory, and it is free or (with
    /// `replace`) a non-directory.
    fn check_target(&self, path: &VPath, replace: bool) -> Result<(), FcError> {
        let (parent, _) = path.split().ok_or_else(|| err(ErrorCode::InvalidParams, "the sandbox root is not a file"))?;
        self.require_dir(&parent)?;
        match self.resolve(path)? {
            Res::Missing => Ok(()),
            Res::Dir { .. } => Err(err(ErrorCode::AlreadyExists, "a directory of that name exists")),
            _ if !replace => Err(err(ErrorCode::AlreadyExists, "an entry of that name exists")),
            _ => Ok(()),
        }
    }

    /// Starts a streamed write (`file.write_begin`): the data goes to a private staging file
    /// within the quota (reserved up front for a known size, else by 4 MiB blocks); nothing is
    /// visible before [`Sandbox::commit_write`]. Dropping the [`Staged`] discards it.
    pub fn begin_write(&mut self, path: &VPath, opts: &WriteOptions) -> Result<Staged, FcError> {
        self.writable()?;
        self.check_target(path, opts.replace)?;
        let extra = overhead(&[path]);
        let first = opts.size_hint.map_or(STREAM_BLOCK, round_up) + extra;
        self.disk_check(first)?;
        let res = self.quota.reserve(first)?;
        let name = name(&format!("w-{}-{}", std::process::id(), STAGED_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let staging = self.staging.try_clone()?;
        let file = staging.create_file(&name, 0o600)?;
        Ok(Staged {
            path: path.clone(),
            opts: *opts,
            name,
            staging,
            file: Some(file),
            res: Some(res),
            extra,
            reserve: self.reserve,
            written: 0,
            pos: 0,
            error: None,
            published: false,
        })
    }

    /// Publishes a streamed write as one change (§5a.2 order: fsync of the data, the blob into
    /// `blobs/`, the journal record); returns its size. The target is checked again: a `create`
    /// never replaces what appeared meanwhile.
    pub fn commit_write(&mut self, mut staged: Staged) -> Result<u64, FcError> {
        self.writable()?;
        self.check_target(&staged.path, staged.opts.replace)?;
        let file = staged.file.take().ok_or_else(|| err(ErrorCode::InvalidTransition, "the write is finished"))?;
        file.sync_all().map_err(|e| io_error(&e, "fsync"))?;
        drop(file);
        fault("sandbox.staged");
        let fp = self.fingerprints(&[&staged.path])?;
        let blob = self.model.generation + 1;
        let bn = blob_name(blob);
        let blob_bytes = self.staging.allocated(&staged.name)?;
        let _ = self.blobs.unlink(&bn);
        self.staging.rename(&staged.name, &self.blobs, &bn, false)?;
        staged.published = true;
        self.blobs.sync()?;
        fault("sandbox.blob");
        let size = staged.written;
        let rec = json!({
            "op": "write",
            "p": hex(staged.path.as_bytes()),
            "blob": blob,
            "size": size,
            "mode": staged.opts.mode & 0o7777,
            "mtime": i64::try_from(staged.opts.mtime_ns.unwrap_or_else(now_ns)).unwrap_or(0),
            "fp": fp,
        });
        let res = staged.res.take().ok_or_else(|| err(ErrorCode::InvalidTransition, "the write is finished"))?;
        self.commit(rec, res, blob_bytes)
            .inspect_err(|_| {
                let _ = self.blobs.unlink(&bn);
            })
            .map(|()| size)
    }

    /// Makes a directory (its parent must exist).
    pub fn create_dir(&mut self, path: &VPath) -> Result<(), FcError> {
        self.writable()?;
        let (parent, _) = path.split().ok_or_else(|| err(ErrorCode::AlreadyExists, "the sandbox root exists"))?;
        self.require_dir(&parent)?;
        if !matches!(self.resolve(path)?, Res::Missing) {
            return Err(err(ErrorCode::AlreadyExists, "an entry of that name exists"));
        }
        let fp = self.fingerprints(&[path])?;
        let res = self.reserve_for(&[path])?;
        self.commit(json!({"op": "mkdir", "p": hex(path.as_bytes()), "mtime": i64::try_from(now_ns()).unwrap_or(0), "fp": fp}), res, 0)
    }

    /// Deletes an entry, a directory with everything below it.
    pub fn remove(&mut self, path: &VPath) -> Result<(), FcError> {
        self.writable()?;
        if path.is_root() {
            return Err(err(ErrorCode::InvalidParams, "the sandbox root cannot be deleted"));
        }
        if matches!(self.resolve(path)?, Res::Missing) {
            return Err(err(ErrorCode::NotFound, "no such entry in the sandbox"));
        }
        let fp = self.fingerprints(&[path])?;
        let res = self.reserve_for(&[path])?;
        self.commit(json!({"op": "remove", "p": hex(path.as_bytes()), "fp": fp}), res, 0)
    }

    /// Renames or moves an entry; never replaces one. A base directory moves by its node only
    /// (O-SB-04): nothing is copied.
    pub fn rename(&mut self, from: &VPath, to: &VPath) -> Result<(), FcError> {
        self.writable()?;
        if from.is_root() || to.is_root() {
            return Err(err(ErrorCode::InvalidParams, "the sandbox root cannot be renamed"));
        }
        if to.is_within(from) {
            return Err(err(ErrorCode::InvalidParams, "cannot move a directory into itself"));
        }
        let kind = match self.resolve(from)? {
            Res::Missing => return Err(err(ErrorCode::NotFound, "no such entry in the sandbox")),
            _ if self.model.node(from).is_some() => "node",
            Res::Dir { .. } => "dir",
            _ => "entry",
        };
        let (to_parent, _) = to.split().ok_or_else(|| err(ErrorCode::InvalidParams, "no target name"))?;
        self.require_dir(&to_parent)?;
        if !matches!(self.resolve(to)?, Res::Missing) {
            return Err(err(ErrorCode::AlreadyExists, "the target exists"));
        }
        let fp = self.fingerprints(&[from, to])?;
        let res = self.reserve_for(&[from, to])?;
        self.commit(json!({"op": "rename", "from": hex(from.as_bytes()), "to": hex(to.as_bytes()), "kind": kind, "fp": fp}), res, 0)
    }

    /// Renames several entries as one change (one journal record): a permutation such as a
    /// swap needs no temporary names (Multi-Rename). Every target must be free or one of the
    /// sources; sources and targets are distinct and none lies inside another source.
    pub fn rename_batch(&mut self, pairs: &[(VPath, VPath)]) -> Result<(), FcError> {
        self.writable()?;
        let pairs: Vec<&(VPath, VPath)> = pairs.iter().filter(|(a, b)| a != b).collect();
        if pairs.is_empty() {
            return Ok(());
        }
        let froms: std::collections::BTreeSet<&VPath> = pairs.iter().map(|(a, _)| a).collect();
        let tos: std::collections::BTreeSet<&VPath> = pairs.iter().map(|(_, b)| b).collect();
        if froms.len() != pairs.len() || tos.len() != pairs.len() {
            return Err(err(ErrorCode::InvalidParams, "every source and every target once"));
        }
        for (from, to) in &pairs {
            if from.is_root() || to.is_root() {
                return Err(err(ErrorCode::InvalidParams, "the sandbox root cannot be renamed"));
            }
            let inside_other = froms.iter().chain(tos.iter()).any(|o| *o != from && *o != to && (to.is_within(o) || from.is_within(o)));
            if to.is_within(from) || inside_other {
                return Err(err(ErrorCode::InvalidParams, "sources and targets must not lie inside one another"));
            }
        }
        let mut list = Vec::new();
        for (from, to) in &pairs {
            let kind = match self.resolve(from)? {
                Res::Missing => return Err(err(ErrorCode::NotFound, format!("{} does not exist", String::from_utf8_lossy(from.as_bytes())))),
                _ if self.model.node(from).is_some() => "node",
                Res::Dir { .. } => "dir",
                _ => "entry",
            };
            let (to_parent, _) = to.split().ok_or_else(|| err(ErrorCode::InvalidParams, "no target name"))?;
            self.require_dir(&to_parent)?;
            if !froms.contains(to) && !matches!(self.resolve(to)?, Res::Missing) {
                return Err(err(ErrorCode::AlreadyExists, format!("{} exists", String::from_utf8_lossy(to.as_bytes()))));
            }
            list.push(json!({"from": hex(from.as_bytes()), "to": hex(to.as_bytes()), "kind": kind}));
        }
        let all: Vec<&VPath> = pairs.iter().flat_map(|(a, b)| [a, b]).collect();
        let fp = self.fingerprints(&all)?;
        let res = self.reserve_for(&all)?;
        self.commit(json!({"op": "renames", "pairs": list, "fp": fp}), res, 0)
    }

    /// Ends writing: compacts the index and leaves the sandbox CLOSED (the lock goes with it).
    pub fn close(mut self) -> Result<(), FcError> {
        if self.mode == Mode::Read {
            return Ok(());
        }
        let body = record::encode(&self.model.to_json());
        write_atomic(&self.dir, INDEX, &body, "sandbox.index_staged")?;
        self.meta.state = State::Closed;
        write_meta(&self.dir, &self.meta)?;
        if let Some(j) = self.journal.take() {
            j.sync_all().map_err(|e| io_error(&e, "fsync journal"))?;
        }
        Ok(())
    }
}

/// One open sandbox shared by a session (engine, VFS, workers): every access takes the lock for
/// the call only. Closing (or dropping the last reference) leaves it CLOSED.
pub struct Shared {
    id: SandboxId,
    label: Option<String>,
    inner: Mutex<Option<Sandbox>>,
}

impl Shared {
    pub fn new(sb: Sandbox) -> Arc<Shared> {
        Arc::new(Shared { id: sb.id(), label: sb.meta.label.clone(), inner: Mutex::new(Some(sb)) })
    }

    pub fn id(&self) -> SandboxId {
        self.id
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// Runs `f` on the open sandbox; `InvalidTransition` once it is closed.
    pub fn with<T>(&self, f: impl FnOnce(&mut Sandbox) -> Result<T, FcError>) -> Result<T, FcError> {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        match g.as_mut() {
            Some(sb) => f(sb),
            None => Err(err(ErrorCode::InvalidTransition, "the sandbox is closed")),
        }
    }

    /// Ends the session's use of the sandbox (CLOSED); later calls fail.
    pub fn close(&self) -> Result<(), FcError> {
        let sb = self.inner.lock().unwrap_or_else(PoisonError::into_inner).take();
        sb.map_or(Ok(()), Sandbox::close)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// A streamed write in progress: a private file in `staging/` and its quota reservation. It
/// can be written and repositioned like a file (packing writes ZIP headers back); growth beyond
/// the reservation reserves 4 MiB more (and checks the disk reserve) or fails with
/// `QuotaExceeded`/`InsufficientSpace` (as `io::Error`, the details in [`Staged::error`]).
/// Dropping it before the commit removes the file and releases the reservation.
pub struct Staged {
    path: VPath,
    opts: WriteOptions,
    name: RawPath,
    staging: DirHandle,
    file: Option<File>,
    res: Option<Reservation>,
    extra: u64,
    reserve: DiskReserve,
    /// The largest end written so far (the size).
    written: u64,
    pos: u64,
    error: Option<FcError>,
    published: bool,
}

impl Staged {
    pub fn path(&self) -> &VPath {
        &self.path
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    /// Why the last write failed, if the sandbox refused it (quota, disk reserve).
    pub fn error(&self) -> Option<&FcError> {
        self.error.as_ref()
    }

    fn refuse(&mut self, e: FcError) -> std::io::Error {
        let kind = match e.code {
            ErrorCode::QuotaExceeded => std::io::ErrorKind::QuotaExceeded,
            ErrorCode::InsufficientSpace | ErrorCode::NoSpace => std::io::ErrorKind::StorageFull,
            _ => std::io::ErrorKind::Other,
        };
        let io = std::io::Error::new(kind, e.message.clone());
        self.error = Some(e);
        io
    }

    /// Makes room for data up to `end` within the reservation.
    fn room(&mut self, end: u64) -> Result<(), FcError> {
        let res = self.res.as_mut().ok_or_else(|| err(ErrorCode::InvalidTransition, "the write is finished"))?;
        while round_up(end.max(self.written)) + self.extra > res.amount() {
            disk_check(&self.staging, self.reserve, STREAM_BLOCK + self.extra)?;
            res.grow(STREAM_BLOCK)?;
        }
        Ok(())
    }
}

impl Write for Staged {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Err(e) = self.room(self.pos + buf.len() as u64) {
            return Err(self.refuse(e));
        }
        let file = self.file.as_mut().ok_or_else(|| std::io::Error::other("the write is finished"))?;
        let n = file.write(buf)?;
        self.pos += n as u64;
        self.written = self.written.max(self.pos);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Seek for Staged {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let file = self.file.as_mut().ok_or_else(|| std::io::Error::other("the write is finished"))?;
        self.pos = std::io::Seek::seek(file, pos)?;
        Ok(self.pos)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.file.take();
        if !self.published {
            let _ = self.staging.unlink(&self.name);
        }
    }
}
