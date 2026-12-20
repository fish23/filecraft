//! Crash journal and conservative recovery (FC-FS-07).
//!
//! An operation appends one JSON record per step before the step's irreversible change, each
//! flushed with `fsync`; a finished operation deletes its journal. After a crash, [`recover`]
//! replays unfinished journals: it only cleans up debris or completes a step whose outcome it can
//! verify, never overwrites foreign changes, reports everything else, and can run repeatedly.
//! The journal of an operation that is still running (here or in another FileCraft) is locked by
//! its process and left alone.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use filecraft_model::{ErrorCode, FcError, Location};
use filecraft_platform::{io_error, path_to_raw, raw_to_path};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);

pub struct Journal {
    file: std::fs::File,
    path: PathBuf,
    dir: PathBuf,
}

fn loc(p: &Path) -> Value {
    Location::Local(path_to_raw(p)).to_json()
}

fn path_of(v: &Value) -> Option<PathBuf> {
    match Location::from_json(v).ok()? {
        Location::Local(raw) => Some(raw_to_path(&raw)),
        _ => None,
    }
}

impl Journal {
    pub fn begin(dir: &Path, kind: &str) -> Result<Journal, FcError> {
        std::fs::create_dir_all(dir).map_err(|e| io_error(&e, "journal directory"))?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = dir.join(format!("{}-{nanos}-{}.jsonl", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let file = std::fs::OpenOptions::new().append(true).create_new(true).open(&path).map_err(|e| io_error(&e, "journal"))?;
        // Released by the kernel when the process ends, however it ends. Where locks do not work,
        // recovery asks whether the process lives.
        let _ = file.try_lock();
        let mut j = Journal { file, path, dir: dir.to_path_buf() };
        if let Err(e) = j.record(json!({"t": "begin", "kind": kind})) {
            j.finish(); // an empty or torn journal is no journal
            return Err(e);
        }
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(j)
    }

    /// Appends one record and flushes it to disk before the caller's next irreversible step.
    pub fn record(&mut self, v: Value) -> Result<(), FcError> {
        let mut line = v.to_string();
        line.push('\n');
        self.file.write_all(line.as_bytes()).and_then(|()| self.file.sync_data()).map_err(|e| io_error(&e, "journal write"))
    }

    pub fn staging_dir(&mut self, dir: &Path) -> Result<(), FcError> {
        self.record(json!({"t": "staging_dir", "dir": loc(dir)}))
    }

    pub fn aside(&mut self, original: &Path, aside: &Path) -> Result<(), FcError> {
        self.record(json!({"t": "aside", "original": loc(original), "aside": loc(aside)}))
    }

    pub fn aside_done(&mut self, original: &Path) -> Result<(), FcError> {
        self.record(json!({"t": "aside_done", "original": loc(original)}))
    }

    pub fn xdev(&mut self, phase: &str, src: &Path, dst: &Path) -> Result<(), FcError> {
        self.record(json!({"t": phase, "src": loc(src), "dst": loc(dst)}))
    }

    pub fn trash(&mut self, src: &Path, info: &Path, file: &Path) -> Result<(), FcError> {
        self.record(json!({"t": "trash", "src": loc(src), "info": loc(info), "file": loc(file)}))
    }

    /// A streamed write (FC-FILE-02) stages in `stage`, a name only that write uses.
    pub fn write_stage(&mut self, stage: &Path) -> Result<(), FcError> {
        self.record(json!({"t": "write_stage", "stage": loc(stage)}))
    }

    /// The operation ended (whatever its result): nothing left to recover.
    pub fn finish(self) {
        let _ = std::fs::remove_file(&self.path);
        if let Ok(d) = std::fs::File::open(&self.dir) {
            let _ = d.sync_all();
        }
    }
}

#[derive(Debug)]
pub struct RecoveryReport {
    pub journal: PathBuf,
    pub actions: Vec<String>,
    pub unresolved: Vec<String>,
}

/// Relative file list with sizes; `None` if unreadable.
fn manifest(root: &Path) -> Option<BTreeSet<(PathBuf, u64, bool)>> {
    let mut out = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let m = std::fs::symlink_metadata(&p).ok()?;
        let rel = p.strip_prefix(root).ok()?.to_path_buf();
        out.insert((rel, if m.is_file() { m.len() } else { 0 }, m.is_dir()));
        if m.is_dir() {
            for e in std::fs::read_dir(&p).ok()? {
                stack.push(e.ok()?.path());
            }
        }
    }
    Some(out)
}

/// Part of the staging names of streamed writes; recovery removes nothing without it.
pub const WRITE_STAGE: &str = ".filecraft-write-";

/// The process that wrote the journal: the first number of its name.
fn pid_of(path: &Path) -> Option<u32> {
    path.file_stem()?.to_str()?.split('-').next()?.parse().ok()
}

/// Whether the operation of this journal is still running: its process holds the lock.
fn in_use(path: &Path) -> bool {
    let Ok(f) = std::fs::File::open(path) else { return false };
    match f.try_lock_shared() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => {
            pid_of(path).is_some_and(|p| p == std::process::id() || Path::new("/proc").join(p.to_string()).exists())
        }
    }
}

/// Removes the staging files process `pid` left in `dir` (`.{name}.{pid}-{n}.craft_tmp`). Those of
/// other processes may be in use: a copy into the same directory can be running right now.
fn sweep(dir: &Path, pid: u32) -> std::io::Result<usize> {
    let mut removed = 0;
    for e in std::fs::read_dir(dir)?.flatten() {
        let ours = e.file_name().to_str().is_some_and(|n| {
            let tail = n.strip_prefix('.').and_then(|n| n.strip_suffix(".craft_tmp")).and_then(|n| n.rsplit_once('.')).map(|(_, t)| t);
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            tail.and_then(|t| t.split_once('-')).is_some_and(|(p, n)| p.parse() == Ok(pid) && digits(n))
        });
        if ours && std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file()) && std::fs::remove_file(e.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn recover_one(path: &Path) -> RecoveryReport {
    let mut rep = RecoveryReport { journal: path.to_path_buf(), actions: Vec::new(), unresolved: Vec::new() };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    // A torn last line (crash mid-append) is ignored; earlier lines were flushed.
    let records: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let has = |t: &str, key: &str, v: &Value| records.iter().any(|r| r["t"] == t && r[key] == *v);
    for r in &records {
        match r["t"].as_str() {
            Some("staging_dir") => {
                if let (Some(dir), Some(pid)) = (path_of(&r["dir"]), pid_of(path)) {
                    match sweep(&dir, pid) {
                        Ok(n) if n > 0 => rep.actions.push(format!("removed {n} staging file(s) in {}", dir.display())),
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => rep.unresolved.push(format!("cannot sweep {}: {e}", dir.display())),
                    }
                }
            }
            Some("aside") if !has("aside_done", "original", &r["original"]) => {
                if let (Some(orig), Some(aside)) = (path_of(&r["original"]), path_of(&r["aside"]))
                    && std::fs::symlink_metadata(&orig).is_err()
                    && std::fs::symlink_metadata(&aside).is_ok()
                {
                    match filecraft_platform::rename_noreplace(&aside, &orig) {
                        Ok(()) => rep.actions.push(format!("restored {}", orig.display())),
                        Err(e) => rep.unresolved.push(format!("cannot restore {}: {e}", orig.display())),
                    }
                }
            }
            Some("xdev_copied") if !has("xdev_removed", "src", &r["src"]) => {
                if let (Some(src), Some(dst)) = (path_of(&r["src"]), path_of(&r["dst"])) {
                    if std::fs::symlink_metadata(&src).is_err() {
                        continue; // already removed before the crash
                    }
                    match (manifest(&src), manifest(&dst)) {
                        (Some(a), Some(b)) if a == b => {
                            let meta = std::fs::symlink_metadata(&src);
                            let removed = match meta {
                                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&src),
                                _ => std::fs::remove_file(&src),
                            };
                            match removed {
                                Ok(()) => rep.actions.push(format!("finished move: removed source {}", src.display())),
                                Err(e) => rep.unresolved.push(format!("cannot remove source {}: {e}", src.display())),
                            }
                        }
                        _ => rep.unresolved.push(format!("{} and its copy {} differ; both kept for you to decide", src.display(), dst.display())),
                    }
                }
            }
            Some("trash") => {
                if let (Some(src), Some(info), Some(file)) = (path_of(&r["src"]), path_of(&r["info"]), path_of(&r["file"])) {
                    let moved = std::fs::symlink_metadata(&file).is_ok();
                    if !moved && std::fs::symlink_metadata(&src).is_ok() && info.exists() && std::fs::remove_file(&info).is_ok() {
                        rep.actions.push(format!("removed orphan {}", info.display()));
                    }
                }
            }
            Some("write_stage") => {
                if let Some(stage) = path_of(&r["stage"])
                    && stage.file_name().is_some_and(|n| n.to_string_lossy().contains(WRITE_STAGE))
                    && std::fs::symlink_metadata(&stage).is_ok_and(|m| m.is_file())
                {
                    match std::fs::remove_file(&stage) {
                        Ok(()) => rep.actions.push(format!("removed the unfinished write {}", stage.display())),
                        Err(e) => rep.unresolved.push(format!("cannot remove {}: {e}", stage.display())),
                    }
                }
            }
            _ => {}
        }
    }
    if rep.unresolved.is_empty() {
        let _ = std::fs::remove_file(path);
    }
    rep
}

/// Recovers every unfinished journal in `journal_dir` whose process is gone. Journals with unresolved items stay, so
/// the next run reports them again; resolved ones are removed (idempotent).
pub fn recover(journal_dir: &Path) -> Vec<RecoveryReport> {
    let Ok(entries) = std::fs::read_dir(journal_dir) else { return Vec::new() };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect();
    paths.sort();
    paths.iter().filter(|p| !in_use(p)).map(|p| recover_one(p)).collect()
}

/// Test-only fault point (`fault-injection` feature): runs the race hook registered for this
/// point on this thread (deterministic race injection, AT-FC-AP-04B), then aborts the process
/// when `FILECRAFT_CRASH_AT` names this point (crash tests). A no-op in shipped builds.
#[inline]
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

/// Race hooks: a test registers what a hostile concurrent process does exactly at a fault
/// point. Thread-local, so parallel tests never see each other's hooks; operations run on the
/// calling thread in these tests.
#[cfg(feature = "fault-injection")]
pub mod race {
    use std::cell::RefCell;

    type Hook = Box<dyn FnMut()>;

    thread_local! {
        static HOOKS: RefCell<Vec<(String, Hook)>> = RefCell::new(Vec::new());
    }

    /// Runs `hook` every time the fault point `point` is reached on this thread.
    pub fn set(point: &str, hook: impl FnMut() + 'static) {
        HOOKS.with(|h| h.borrow_mut().push((point.to_owned(), Box::new(hook))));
    }

    /// Removes all hooks of this thread.
    pub fn clear() {
        HOOKS.with(|h| h.borrow_mut().clear());
    }

    type GlobalHook = Box<dyn FnMut() + Send>;

    static GLOBAL: std::sync::Mutex<Vec<(String, GlobalHook)>> = std::sync::Mutex::new(Vec::new());

    /// Like [`set`], for every thread (operations in queue workers). Use only in a test binary
    /// with a single test: the hook fires for anything reaching the point.
    pub fn set_global(point: &str, hook: impl FnMut() + Send + 'static) {
        GLOBAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((point.to_owned(), Box::new(hook)));
    }

    pub fn clear_global() {
        GLOBAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }

    pub(crate) fn run(point: &str) {
        {
            let mut g = GLOBAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for (p, hook) in g.iter_mut() {
                if p == point {
                    hook();
                }
            }
        }
        // Taken out while running, so a hook may itself reach fault points without re-entering.
        let mut hooks = HOOKS.with(|h| std::mem::take(&mut *h.borrow_mut()));
        for (p, hook) in &mut hooks {
            if p == point {
                hook();
            }
        }
        HOOKS.with(|h| {
            let mut cur = h.borrow_mut();
            hooks.append(&mut cur);
            *cur = hooks;
        });
    }
}

/// What a journal may need: it never takes the last of a disk (D-50).
const JOURNAL_ROOM: u64 = 64 << 10;

/// `false` when a journal in `dir` would compete for the last space of its disk: `keep` bytes
/// there belong to the operation itself. Unknown counts as room (writing the journal then tells).
pub(crate) fn has_room(dir: &Path, keep: u64) -> bool {
    filecraft_platform::free_bytes(dir).map_or(true, |free| free >= keep.saturating_add(JOURNAL_ROOM))
}

/// D-50: a step that loses nothing in a crash even unrecorded goes on when only the journal's
/// own disk is full; any other journal failure still refuses the step.
pub(crate) fn disk_full(e: &FcError) -> bool {
    e.code == ErrorCode::NoSpace
}

pub(crate) fn journal_error(e: FcError) -> FcError {
    FcError::new(ErrorCode::Io, format!("crash journal unavailable, refusing the step: {}", e.message))
}
