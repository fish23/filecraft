//! Filesystem operations (SPEC §6): planning and running F5 copy and F7 mkdir.
//!
//! Every file is streamed into a staging file beside the target, flushed, checked against the
//! source's stamp and only then published: without overwrite by a no-clobber link, with
//! overwrite by an atomic rename (fc-atomic), so the original target stays until that commit
//! point (FC-FS-03). Decisions go through [`OpUi`] as frontend-neutral requests (FC-ARC-10).
//! Journal and crash recovery (FC-FS-07) build on this in the next slice.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;

use filecraft_model::{DecisionOption, DecisionRequest, DecisionResponse, ErrorCode, FcError, FileIdentity, Location, OpState, ProgressEvent};
use filecraft_platform::{FileStamp, io_error, lstat_stamp, open_file_nofollow, path_to_raw, raw_to_path, rename_noreplace, rename_replace};

mod journal;
pub mod rename;
#[cfg(feature = "fault-injection")]
pub use journal::race;
use journal::{Journal, journal_error};
pub use journal::{RecoveryReport, fault, recover};

const CHUNK: usize = 4 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CollisionPolicy {
    Ask,
    Fail,
    Skip,
    Overwrite,
    Rename,
    RenameExisting,
    OverwriteOlder,
    OverwriteNewer,
    OverwriteDifferentSize,
    OverwriteSmaller,
    OverwriteLarger,
    SkipIdentical,
}

impl CollisionPolicy {
    pub fn parse(s: &str) -> Option<CollisionPolicy> {
        Some(match s {
            "ask" => CollisionPolicy::Ask,
            "fail" => CollisionPolicy::Fail,
            "skip" | "skip_all" => CollisionPolicy::Skip,
            "overwrite" | "overwrite_all" => CollisionPolicy::Overwrite,
            "rename" | "rename_all" => CollisionPolicy::Rename,
            "rename_existing" => CollisionPolicy::RenameExisting,
            "overwrite_older" => CollisionPolicy::OverwriteOlder,
            "overwrite_newer" => CollisionPolicy::OverwriteNewer,
            "overwrite_different_size" => CollisionPolicy::OverwriteDifferentSize,
            "overwrite_smaller" => CollisionPolicy::OverwriteSmaller,
            "overwrite_larger" => CollisionPolicy::OverwriteLarger,
            "skip_identical" => CollisionPolicy::SkipIdentical,
            _ => return None,
        })
    }
}

pub struct CopyOptions {
    pub policy: CollisionPolicy,
    /// Modification times closer than this count as equal (FAT and network filesystems).
    pub mtime_tolerance_ns: i128,
    /// Where the crash journal goes (FC-FS-07); `None` = no journal.
    pub journal_dir: Option<PathBuf>,
    /// FC-FS-09 direct write (no staging, no guarantees): only by explicit human choice.
    pub direct: bool,
    /// Restricted session (ADDON Access Policy): symbolic links are never created.
    pub no_symlinks: bool,
}

impl Default for CopyOptions {
    fn default() -> Self {
        CopyOptions { policy: CollisionPolicy::Ask, mtime_tolerance_ns: 2_000_000_000, journal_dir: None, direct: false, no_symlinks: false }
    }
}

/// What a running operation needs from its frontend.
pub trait OpUi {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse;
    fn progress(&mut self, ev: &ProgressEvent);
    fn cancelled(&self) -> bool;
    /// Whether the user asked to pause (FC-FS-10).
    fn paused(&self) -> bool {
        false
    }
    /// Blocks until resumed or cancelled.
    fn wait_while_paused(&mut self) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ItemKind {
    Dir,
    File,
    Symlink,
    Special,
}

#[derive(Clone, Debug)]
struct Item {
    src: PathBuf,
    rel: PathBuf,
    kind: ItemKind,
    size: u64,
}

/// An immutable copy plan (FC-MOD-04): what will be copied where.
#[derive(Debug)]
pub struct Plan {
    dest_dir: PathBuf,
    items: Vec<Item>,
    total_bytes: u64,
}

impl Plan {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

#[derive(Debug)]
pub struct Report {
    pub state: OpState,
    pub copied: u64,
    pub skipped: u64,
    pub failed: Vec<(PathBuf, FcError)>,
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn kind_of(m: &std::fs::Metadata) -> ItemKind {
    let ft = m.file_type();
    if ft.is_symlink() {
        ItemKind::Symlink
    } else if ft.is_dir() {
        ItemKind::Dir
    } else if ft.is_file() {
        ItemKind::File
    } else {
        ItemKind::Special
    }
}

/// Plans copying `sources` into `dest_dir`. Symlinks are never followed; copying a directory
/// into itself, or a file onto itself, is refused here, before anything changes.
pub fn plan_copy(sources: &[PathBuf], dest_dir: &Path) -> Result<Plan, FcError> {
    let dest_real = std::fs::canonicalize(dest_dir).map_err(|e| io_error(&e, "destination"))?;
    if !dest_real.is_dir() {
        return Err(FcError::new(ErrorCode::NotADirectory, "destination is not a directory"));
    }
    let mut items = Vec::new();
    let mut total_bytes = 0u64;
    for src in sources {
        let name = src.file_name().ok_or_else(|| invalid("source has no name"))?;
        let parent = src.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent_real = std::fs::canonicalize(parent).map_err(|e| io_error(&e, "source"))?;
        let meta = std::fs::symlink_metadata(src).map_err(|e| io_error(&e, "source"))?;
        if parent_real == dest_real {
            return Err(invalid("source and destination are the same directory"));
        }
        if meta.is_dir() && dest_real.starts_with(parent_real.join(name)) {
            return Err(invalid("cannot copy a directory into itself"));
        }
        walk(src, PathBuf::from(name), meta, &mut items, &mut total_bytes)?;
    }
    Ok(Plan { dest_dir: dest_real, items, total_bytes })
}

/// Adds `src` (as `rel` under the destination) and, for a directory, its tree in pre-order.
fn walk(src: &Path, rel: PathBuf, meta: std::fs::Metadata, items: &mut Vec<Item>, total_bytes: &mut u64) -> Result<(), FcError> {
    {
        let mut stack = vec![(src.to_path_buf(), rel, meta)];
        while let Some((path, rel, meta)) = stack.pop() {
            let kind = kind_of(&meta);
            let size = if kind == ItemKind::File { meta.len() } else { 0 };
            *total_bytes = total_bytes.saturating_add(size);
            items.push(Item { src: path.clone(), rel: rel.clone(), kind, size });
            if kind == ItemKind::Dir {
                let mut children: Vec<_> =
                    std::fs::read_dir(&path).map_err(|e| io_error(&e, "read directory"))?.filter_map(Result::ok).map(|e| e.file_name()).collect();
                children.sort();
                for child in children.into_iter().rev() {
                    let p = path.join(&child);
                    let m = std::fs::symlink_metadata(&p).map_err(|e| io_error(&e, "source"))?;
                    stack.push((p, rel.join(&child), m));
                }
            }
        }
    }
    Ok(())
}

/// `F7`: creates one directory; never replaces anything.
pub fn mkdir(path: &Path) -> Result<(), FcError> {
    std::fs::create_dir(path).map_err(|e| io_error(&e, "create directory"))
}

/// Splits a name into stem and extension at the first `.` that is not the leading one, on raw
/// bytes: names need not be UTF-8 and stay byte-exact (review B5).
fn split_stem(name: &[u8]) -> (&[u8], &[u8]) {
    match name.iter().skip(1).position(|&b| b == b'.') {
        Some(i) => name.split_at(i + 1),
        None => (name, b""),
    }
}

/// `stem` + `middle` + `ext` as a file name (bytes, never re-encoded).
fn with_middle(stem: &[u8], middle: &str, ext: &[u8]) -> OsString {
    OsString::from_vec([stem, middle.as_bytes(), ext].concat())
}

/// `name (2).ext`, `name (3).ext`, … (or `name (old).ext`, `name (old 2).ext`, …): the first
/// name that does not exist. Byte-exact for any name.
fn free_name(path: &Path, old: bool) -> PathBuf {
    let name = path.file_name().map(OsStr::as_bytes).unwrap_or_default();
    let (stem, ext) = split_stem(name);
    let dir = path.parent().unwrap_or(Path::new("."));
    (1u64..)
        .map(|n| match (old, n) {
            (true, 1) => with_middle(stem, " (old)", ext),
            (true, n) => with_middle(stem, &format!(" (old {n})"), ext),
            (false, n) => with_middle(stem, &format!(" ({})", n + 1), ext),
        })
        .map(|candidate| dir.join(candidate))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or_else(|| path.to_path_buf())
}

/// How one collision is resolved.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Overwrite,
    Skip,
    Rename,
    RenameExisting,
    Cancel,
    /// Needs the user (or fails without one).
    Undecided,
}

struct Facts {
    src: FileStamp,
    dst: FileStamp,
    tolerance: i128,
}

impl Facts {
    fn target_older(&self) -> bool {
        self.dst.mtime_ns < self.src.mtime_ns - self.tolerance
    }
    fn target_newer(&self) -> bool {
        self.dst.mtime_ns > self.src.mtime_ns + self.tolerance
    }
    fn identical(&self) -> bool {
        self.src.size == self.dst.size && !self.target_older() && !self.target_newer()
    }
}

/// Applies a rule to one collision. Conditional rules overwrite when their condition holds and
/// skip otherwise (as in Total Commander); `skip_identical` leaves differing files undecided.
fn by_rule(policy: CollisionPolicy, facts: Option<&Facts>) -> Action {
    let cond = |c: bool| if c { Action::Overwrite } else { Action::Skip };
    match (policy, facts) {
        (CollisionPolicy::Skip, _) => Action::Skip,
        (CollisionPolicy::Overwrite, _) => Action::Overwrite,
        (CollisionPolicy::Rename, _) => Action::Rename,
        (CollisionPolicy::RenameExisting, _) => Action::RenameExisting,
        (CollisionPolicy::OverwriteOlder, Some(f)) => cond(f.target_older()),
        (CollisionPolicy::OverwriteNewer, Some(f)) => cond(f.target_newer()),
        (CollisionPolicy::OverwriteDifferentSize, Some(f)) => cond(f.src.size != f.dst.size),
        (CollisionPolicy::OverwriteSmaller, Some(f)) => cond(f.dst.size < f.src.size),
        (CollisionPolicy::OverwriteLarger, Some(f)) => cond(f.dst.size > f.src.size),
        (CollisionPolicy::SkipIdentical, Some(f)) if f.identical() => Action::Skip,
        // Ask, Fail, SkipIdentical on differing files, or a conditional rule where a directory
        // or symlink is involved: someone has to decide.
        _ => Action::Undecided,
    }
}

const OPTIONS: &[(&str, &str)] = &[
    ("overwrite", "Overwrite"),
    ("skip", "Skip"),
    ("rename", "Rename copy"),
    ("rename_existing", "Rename existing"),
    ("cancel", "Cancel"),
    ("overwrite_older", "Overwrite if older"),
    ("overwrite_newer", "Overwrite if newer"),
    ("overwrite_different_size", "Overwrite if size differs"),
    ("overwrite_smaller", "Overwrite if smaller"),
    ("overwrite_larger", "Overwrite if larger"),
    ("skip_identical", "Skip if identical"),
];

struct Runner<'a> {
    opts: &'a CopyOptions,
    ui: &'a mut dyn OpUi,
    state: OpState,
    rule: Option<CollisionPolicy>,
    next_request: u64,
    done_bytes: u64,
    done_items: u64,
    total_bytes: u64,
    total_items: u64,
    report: Report,
    journal: Option<Journal>,
    staged_dirs: std::collections::BTreeSet<PathBuf>,
}

enum ItemOutcome {
    Done,
    Skipped,
    Cancelled,
}

impl Runner<'_> {
    fn go(&mut self, to: OpState) {
        // The automaton is part of the contract; an illegal edge here is a bug.
        self.state = self.state.transition(to).unwrap_or_else(|e| panic!("operation automaton: {e}"));
    }

    /// Writes a journal record before an irreversible step; no journal, no step.
    fn jrec(&mut self, f: impl FnOnce(&mut Journal) -> Result<(), FcError>) -> Result<(), FcError> {
        match &mut self.journal {
            Some(j) => f(j).map_err(journal_error),
            None => Ok(()),
        }
    }

    fn note_staging(&mut self, target: &Path) -> Result<(), FcError> {
        let dir = target.parent().unwrap_or(Path::new(".")).to_path_buf();
        if self.journal.is_some() && self.staged_dirs.insert(dir.clone()) {
            self.jrec(|j| j.staging_dir(&dir))?;
        }
        Ok(())
    }

    /// A safe checkpoint: honours a pause request (Running → Paused → Running) and reports
    /// whether the operation is cancelled.
    fn checkpoint(&mut self) -> bool {
        if self.ui.paused() && !self.ui.cancelled() {
            self.go(OpState::Paused);
            self.ui.wait_while_paused();
            if self.ui.cancelled() {
                return true;
            }
            self.go(OpState::Running);
        }
        self.ui.cancelled()
    }

    fn progress(&mut self) {
        let ev = ProgressEvent {
            operation_id: 0,
            done_bytes: self.done_bytes,
            total_bytes: Some(self.total_bytes),
            done_items: self.done_items,
            total_items: Some(self.total_items),
        };
        self.ui.progress(&ev);
    }

    fn resolve(&mut self, dst: &Path, facts: Option<&Facts>) -> Action {
        let action = by_rule(self.rule.unwrap_or(self.opts.policy), facts);
        if action != Action::Undecided || self.opts.policy != CollisionPolicy::Ask {
            return action;
        }
        self.ask(dst, facts)
    }

    fn ask(&mut self, dst: &Path, facts: Option<&Facts>) -> Action {
        self.next_request += 1;
        let message = match facts {
            Some(f) => {
                let newer = if f.target_newer() {
                    "target"
                } else if f.target_older() {
                    "source"
                } else {
                    "neither (within tolerance)"
                };
                format!(
                    "{} already exists.\nsource: {} B, modified {} s\ntarget: {} B, modified {} s\nnewer: {newer}",
                    dst.display(),
                    f.src.size,
                    f.src.mtime_ns / 1_000_000_000,
                    f.dst.size,
                    f.dst.mtime_ns / 1_000_000_000,
                )
            }
            None => format!("{} already exists.", dst.display()),
        };
        let req = DecisionRequest {
            id: self.next_request,
            operation_id: None,
            kind: "collision".into(),
            message,
            subject: Some(Location::Local(path_to_raw(dst))),
            options: OPTIONS.iter().map(|(id, label)| DecisionOption::new(id, label)).collect(),
            apply_to_rest: true,
        };
        let waiting = self.state == OpState::Running;
        if waiting {
            self.go(OpState::WaitingDecisionRunning);
        }
        let answer = self.ui.decide(&req);
        if waiting {
            self.go(OpState::Running);
        }
        if !req.accepts(&answer) || answer.option == "cancel" {
            return Action::Cancel;
        }
        let Some(policy) = CollisionPolicy::parse(&answer.option) else { return Action::Cancel };
        if answer.apply_to_rest {
            self.rule = Some(policy);
        }
        match by_rule(policy, facts) {
            // A conditional answer about a directory/symlink, or skip_identical on differing
            // files: the user chose not to overwrite.
            Action::Undecided => Action::Skip,
            a => a,
        }
    }

    /// Copies one file. `overwrite`: the identity of the existing target examined at the collision
    /// check, which is to be replaced (`None`: the target must not exist).
    fn copy_file(&mut self, src: &Path, dst: &Path, overwrite: Option<FileIdentity>) -> Result<ItemOutcome, FcError> {
        self.note_staging(dst)?;
        let (mut file, stamp) = open_file_nofollow(src)?;
        let meta = file.metadata().map_err(|e| io_error(&e, "source"))?;
        let mut cancelled = false;
        let direct = self.opts.direct;
        let mut write = |out: &mut std::fs::File| -> std::io::Result<()> {
            let mut buf = vec![0u8; CHUNK.min(usize::try_from(stamp.size).unwrap_or(CHUNK).max(1))];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if self.checkpoint() {
                    cancelled = true;
                    return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
                }
                out.write_all(&buf[..n])?;
                self.done_bytes += n as u64;
                self.progress();
            }
            fault("copy.staged");
            out.set_permissions(meta.permissions())?;
            out.set_modified(meta.modified()?)?;
            Ok(())
        };
        // Right before publishing: the source must still be what we read (FC-FS-03).
        let changed = std::cell::Cell::new(false);
        let check = |_: &Path| -> std::io::Result<()> {
            match lstat_stamp(src) {
                Ok(now) if now == stamp => Ok(()),
                _ => {
                    changed.set(true);
                    Err(std::io::Error::other("source changed during copy"))
                }
            }
        };
        let result = if direct {
            // FC-FS-09: straight into the target, no staging and no guarantees.
            // Even here: never through a symlink, never a file swapped in after the check, and never
            // removing a file this copy did not create (review B2).
            fault("copy.direct.before_open");
            let mut out = match overwrite {
                Some(examined) => filecraft_platform::open_existing_for_overwrite(dst, examined)?,
                None => std::fs::OpenOptions::new().write(true).create_new(true).open(dst).map_err(|e| io_error(&e, "create target"))?,
            };
            let ours = out.metadata().ok().map(|m| (m.dev(), m.ino()));
            let res = write(&mut out).and_then(|()| out.sync_all());
            if res.is_err() && overwrite.is_none() {
                // Best effort, no half-written new file; only while the name still holds ours.
                if let (Some(ours), Ok(now)) = (ours, std::fs::symlink_metadata(dst))
                    && (now.dev(), now.ino()) == ours
                {
                    let _ = std::fs::remove_file(dst);
                }
            }
            res
        } else if overwrite.is_some() {
            fault("copy.before_publish");
            fc_atomic::atomic_write_checked(dst, write, check)
        } else {
            fc_atomic::write_new_checked(dst, write, check)
        };
        match result {
            Ok(()) => Ok(ItemOutcome::Done),
            Err(_) if cancelled => Ok(ItemOutcome::Cancelled),
            Err(_) if changed.get() => Err(FcError::new(ErrorCode::StaleGeneration, "source changed during copy; not published")),
            Err(e) => Err(io_error(&e, "copy")),
        }
    }

    fn copy_item(&mut self, item: &Item, dst: &Path) -> Result<ItemOutcome, FcError> {
        let mut aside_of: Option<PathBuf> = None;
        let outcome = self.copy_item_inner(item, dst, &mut aside_of);
        if let (Ok(ItemOutcome::Done), Some(orig)) = (&outcome, &aside_of) {
            self.jrec(|j| j.aside_done(orig))?;
        }
        outcome
    }

    fn copy_item_inner(&mut self, item: &Item, dst: &Path, aside_of: &mut Option<PathBuf>) -> Result<ItemOutcome, FcError> {
        let mut target = dst.to_path_buf();
        let mut overwrite = None;
        if let Ok(existing) = std::fs::symlink_metadata(dst) {
            if item.kind == ItemKind::Dir && existing.is_dir() {
                return Ok(ItemOutcome::Done); // merge into the existing directory
            }
            let facts = if item.kind == ItemKind::File && existing.is_file() {
                Some(Facts { src: lstat_stamp(&item.src)?, dst: lstat_stamp(dst)?, tolerance: self.opts.mtime_tolerance_ns })
            } else {
                None
            };
            match self.resolve(dst, facts.as_ref()) {
                Action::Cancel => return Ok(ItemOutcome::Cancelled),
                Action::Skip => return Ok(ItemOutcome::Skipped),
                Action::Undecided => return Err(FcError::new(ErrorCode::AlreadyExists, format!("{} exists", dst.display()))),
                Action::Rename => target = free_name(dst, false),
                Action::RenameExisting => {
                    let aside = free_name(dst, true);
                    self.jrec(|j| j.aside(dst, &aside))?;
                    std::fs::rename(dst, &aside).map_err(|e| io_error(&e, "rename existing"))?;
                    fault("copy.renamed_existing");
                    *aside_of = Some(dst.to_path_buf());
                }
                Action::Overwrite => {
                    if item.kind != ItemKind::File || !existing.is_file() {
                        return Err(FcError::new(ErrorCode::AlreadyExists, "only a file can overwrite a file"));
                    }
                    overwrite = Some(FileIdentity { dev: existing.dev(), ino: existing.ino() });
                }
            }
        }
        match item.kind {
            ItemKind::Dir => std::fs::create_dir(&target).map(|()| ItemOutcome::Done).map_err(|e| io_error(&e, "create directory")),
            ItemKind::File => self.copy_file(&item.src, &target, overwrite),
            ItemKind::Symlink if self.opts.no_symlinks => {
                Err(FcError::new(ErrorCode::PolicyDenied, "symbolic links are not copied in a restricted session"))
            }
            ItemKind::Symlink => {
                let link = std::fs::read_link(&item.src).map_err(|e| io_error(&e, "read link"))?;
                std::os::unix::fs::symlink(link, &target).map(|()| ItemOutcome::Done).map_err(|e| io_error(&e, "create link"))
            }
            ItemKind::Special => Err(FcError::new(ErrorCode::PolicyDenied, "special files (sockets, FIFOs, devices) are not copied")),
        }
    }
}

/// Runs a plan. Every item ends as copied, skipped or failed; the report's state follows the
/// operation automaton (SPEC §6.1).
pub fn run_copy(plan: &Plan, opts: &CopyOptions, ui: &mut dyn OpUi) -> Report {
    let mut r = new_runner(opts, ui, plan);
    if let Err(e) = preflight(plan, opts).and_then(|()| open_journal(&mut r, "copy")) {
        r.report.failed.push((plan.dest_dir.clone(), e));
        r.go(OpState::Planning);
        r.go(OpState::Failed);
        r.report.state = r.state;
        return r.report;
    }
    r.go(OpState::Planning);
    r.go(OpState::Ready);
    let mut cancelled = r.ui.cancelled();
    if !cancelled {
        r.go(OpState::Running);
    }
    let mut skipped_dirs: Vec<PathBuf> = Vec::new();
    // Directory modes and times are applied after their contents (a read-only source directory
    // must not block copying into its copy).
    let mut dir_meta: Vec<(PathBuf, std::fs::Metadata)> = Vec::new();
    for item in &plan.items {
        if cancelled || r.checkpoint() {
            cancelled = true;
            break;
        }
        if skipped_dirs.iter().any(|d| item.rel.starts_with(d) && item.rel != *d) {
            continue;
        }
        let dst = plan.dest_dir.join(&item.rel);
        match r.copy_item(item, &dst) {
            Ok(ItemOutcome::Done) => {
                if item.kind == ItemKind::Dir
                    && let Ok(m) = std::fs::symlink_metadata(&item.src)
                {
                    dir_meta.push((dst.clone(), m));
                }
                r.go(OpState::Committing);
                r.report.copied += 1;
                r.done_items += 1;
                if item.kind != ItemKind::File {
                    r.progress();
                }
                r.go(OpState::Running);
            }
            Ok(ItemOutcome::Skipped) => {
                r.report.skipped += 1;
                r.done_items += 1;
                r.done_bytes += item.size;
                if item.kind == ItemKind::Dir {
                    skipped_dirs.push(item.rel.clone());
                }
            }
            Ok(ItemOutcome::Cancelled) => {
                cancelled = true;
                break;
            }
            Err(e) => {
                if item.kind == ItemKind::Dir {
                    skipped_dirs.push(item.rel.clone());
                }
                r.report.failed.push((item.src.clone(), e));
            }
        }
    }
    for (dir, meta) in dir_meta.iter().rev() {
        let _ = std::fs::set_permissions(dir, meta.permissions());
        if let (Ok(f), Ok(t)) = (std::fs::File::open(dir), meta.modified()) {
            let _ = f.set_modified(t);
        }
    }
    finish(r, cancelled)
}

/// Free space check before anything is written (FC-FS-03/09). The safe path needs the full size
/// (staging next to an existing target); a direct overwrite reuses the target's space.
fn preflight(plan: &Plan, opts: &CopyOptions) -> Result<(), FcError> {
    let mut needed = plan.total_bytes;
    if opts.direct && matches!(opts.policy, CollisionPolicy::Overwrite) {
        for item in plan.items.iter().filter(|i| i.kind == ItemKind::File) {
            if let Ok(m) = std::fs::symlink_metadata(plan.dest_dir.join(&item.rel))
                && m.is_file()
            {
                needed = needed.saturating_sub(m.len().min(item.size));
            }
        }
    }
    let free = filecraft_platform::free_bytes(&plan.dest_dir)?;
    if needed > free {
        return Err(FcError::new(ErrorCode::InsufficientSpace, format!("the copy needs {needed} B, the destination has {free} B free"))
            .with_details(serde_json::json!({"needed": needed, "free": free, "direct_possible": !opts.direct})));
    }
    Ok(())
}

fn new_runner<'a>(opts: &'a CopyOptions, ui: &'a mut dyn OpUi, plan: &Plan) -> Runner<'a> {
    Runner {
        opts,
        ui,
        state: OpState::Queued,
        rule: None,
        next_request: 0,
        done_bytes: 0,
        done_items: 0,
        total_bytes: plan.total_bytes,
        total_items: plan.items.len() as u64,
        report: Report { state: OpState::Queued, copied: 0, skipped: 0, failed: Vec::new() },
        journal: None,
        staged_dirs: std::collections::BTreeSet::new(),
    }
}

/// Opens the crash journal when configured; `Err` means the operation must not start.
fn open_journal(r: &mut Runner<'_>, kind: &str) -> Result<(), FcError> {
    if let Some(dir) = &r.opts.journal_dir {
        r.journal = Some(Journal::begin(dir, kind).map_err(journal_error)?);
    }
    Ok(())
}

fn finish(mut r: Runner<'_>, cancelled: bool) -> Report {
    if let Some(j) = r.journal.take() {
        j.finish();
    }
    let copied = r.report.copied > 0;
    if cancelled {
        r.go(OpState::Cancelling);
        r.go(if copied { OpState::Partial } else { OpState::Cancelled });
    } else if r.report.failed.is_empty() {
        r.go(OpState::Committing);
        r.go(OpState::Completed);
    } else {
        r.go(if copied { OpState::Partial } else { OpState::Failed });
    }
    r.report.state = r.state;
    r.report
}

/// F6: moves `sources` into `dest_dir`. On one filesystem each top-level item is renamed
/// without replacing anything (identity kept); across filesystems it is copied with the same
/// verified publish as F5 and the source is removed only after its whole copy succeeded
/// (FC-FS-04). Collisions follow [`CopyOptions::policy`].
pub fn run_move(sources: &[PathBuf], dest_dir: &Path, opts: &CopyOptions, ui: &mut dyn OpUi) -> Result<Report, FcError> {
    let plan = plan_copy(sources, dest_dir)?; // validates: not into itself, not onto itself
    let mut r = new_runner(opts, ui, &plan);
    open_journal(&mut r, "move")?;
    r.go(OpState::Planning);
    r.go(OpState::Ready);
    let mut cancelled = r.ui.cancelled();
    if !cancelled {
        r.go(OpState::Running);
    }
    // Every item ends as moved, skipped or failed: an error about one source never aborts the
    // operation after others already moved (truthful Partial, journal closed; review B4).
    for src in sources {
        if cancelled || r.checkpoint() {
            cancelled = true;
            break;
        }
        let Some(name) = src.file_name() else { continue };
        let dst = plan.dest_dir.join(name);
        let mut target = dst.clone();
        let mut replace = false;
        // The existing target set aside by "rename existing" (journaled like F5 does).
        let mut aside: Option<PathBuf> = None;
        if let Ok(existing) = std::fs::symlink_metadata(&dst) {
            let src_meta = match std::fs::symlink_metadata(src) {
                Ok(m) => m,
                Err(e) => {
                    r.report.failed.push((src.clone(), io_error(&e, "source")));
                    continue;
                }
            };
            let facts = if src_meta.is_file() && existing.is_file() {
                match (lstat_stamp(src), lstat_stamp(&dst)) {
                    (Ok(s), Ok(d)) => Some(Facts { src: s, dst: d, tolerance: opts.mtime_tolerance_ns }),
                    (Err(e), _) | (_, Err(e)) => {
                        r.report.failed.push((src.clone(), e));
                        continue;
                    }
                }
            } else {
                None
            };
            match r.resolve(&dst, facts.as_ref()) {
                Action::Cancel => {
                    cancelled = true;
                    break;
                }
                Action::Skip => {
                    r.report.skipped += 1;
                    continue;
                }
                Action::Undecided => {
                    r.report.failed.push((src.clone(), FcError::new(ErrorCode::AlreadyExists, format!("{} exists", dst.display()))));
                    continue;
                }
                Action::Rename => target = free_name(&dst, false),
                Action::RenameExisting => {
                    let to = free_name(&dst, true);
                    if let Err(e) = r.jrec(|j| j.aside(&dst, &to)) {
                        r.report.failed.push((src.clone(), e));
                        continue;
                    }
                    if let Err(e) = std::fs::rename(&dst, &to) {
                        r.report.failed.push((src.clone(), io_error(&e, "rename existing")));
                        continue;
                    }
                    fault("move.renamed_existing");
                    aside = Some(to);
                }
                Action::Overwrite => {
                    if !(src_meta.is_file() && existing.is_file()) {
                        r.report.failed.push((src.clone(), FcError::new(ErrorCode::AlreadyExists, "only a file can overwrite a file")));
                        continue;
                    }
                    replace = true;
                }
            }
        }
        let renamed = if replace { rename_replace(src, &target) } else { rename_noreplace(src, &target) };
        let moved = match renamed {
            Ok(()) => {
                r.go(OpState::Committing);
                r.report.copied += 1;
                r.done_items += 1;
                r.progress();
                r.go(OpState::Running);
                fault("move.item_done");
                true
            }
            Err(e) if e.code == ErrorCode::CrossDevice => match move_across_devices(&mut r, src, &target, name, replace, &plan.dest_dir, opts) {
                XdevOutcome::Moved => true,
                XdevOutcome::NotMoved => false,
                XdevOutcome::Cancelled => {
                    restore_aside(&mut r, aside.as_deref(), &dst);
                    cancelled = true;
                    break;
                }
            },
            Err(e) => {
                r.report.failed.push((src.clone(), e));
                false
            }
        };
        if moved {
            if aside.is_some() {
                let _ = r.jrec(|j| j.aside_done(&dst));
            }
        } else {
            restore_aside(&mut r, aside.as_deref(), &dst);
        }
    }
    Ok(finish(r, cancelled))
}

enum XdevOutcome {
    Moved,
    NotMoved,
    Cancelled,
}

/// One top-level item of F6 across filesystems: copied under the final name with the verified
/// publish of F5, the source removed only after the whole copy arrived. Failures go to the report.
fn move_across_devices(
    r: &mut Runner<'_>,
    src: &Path,
    target: &Path,
    name: &OsStr,
    replace: bool,
    dest_dir: &Path,
    opts: &CopyOptions,
) -> XdevOutcome {
    let fail = |r: &mut Runner<'_>, e: FcError| {
        r.report.failed.push((src.to_path_buf(), e));
        XdevOutcome::NotMoved
    };
    let meta = match std::fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) => return fail(r, io_error(&e, "source")),
    };
    let mut sub = Plan { dest_dir: dest_dir.to_path_buf(), items: Vec::new(), total_bytes: 0 };
    let rel = PathBuf::from(target.file_name().unwrap_or(name));
    if let Err(e) = walk(src, rel, meta.clone(), &mut sub.items, &mut sub.total_bytes) {
        return fail(r, e);
    }
    let policy = if replace { CollisionPolicy::Overwrite } else { CollisionPolicy::Fail };
    let sub_opts = CopyOptions {
        policy,
        mtime_tolerance_ns: opts.mtime_tolerance_ns,
        journal_dir: opts.journal_dir.clone(),
        direct: opts.direct,
        no_symlinks: opts.no_symlinks,
    };
    if let Err(e) = r.jrec(|j| j.xdev("xdev", src, target)) {
        return fail(r, e);
    }
    let sub_report = run_copy(&sub, &sub_opts, &mut *r.ui);
    r.report.copied += sub_report.copied;
    r.report.skipped += sub_report.skipped;
    match sub_report.state {
        OpState::Completed => {
            if let Err(e) = r.jrec(|j| j.xdev("xdev_copied", src, target)) {
                return fail(r, e);
            }
            fault("move.xdev_copied");
            let removed = if meta.is_dir() { std::fs::remove_dir_all(src) } else { std::fs::remove_file(src) };
            match removed {
                Ok(()) => {
                    let _ = r.jrec(|j| j.xdev("xdev_removed", src, target));
                    XdevOutcome::Moved
                }
                // The copy is complete at the target; only the source stays behind.
                Err(e) => {
                    r.report.failed.push((src.to_path_buf(), io_error(&e, "remove source after copy")));
                    XdevOutcome::Moved
                }
            }
        }
        OpState::Cancelled | OpState::Cancelling => XdevOutcome::Cancelled,
        _ => {
            r.report.failed.extend(sub_report.failed);
            XdevOutcome::NotMoved
        }
    }
}

/// The item did not arrive: the existing target set aside goes back under its name, never over
/// anything that appeared there meanwhile (then it stays aside and the report says where).
fn restore_aside(r: &mut Runner<'_>, aside: Option<&Path>, original: &Path) {
    let Some(aside) = aside else { return };
    match rename_noreplace(aside, original) {
        Ok(()) => {
            let _ = r.jrec(|j| j.aside_done(original));
        }
        Err(e) => r.report.failed.push((
            original.to_path_buf(),
            FcError::new(e.code, format!("the existing {} could not be put back; it stays as {}", original.display(), aside.display())),
        )),
    }
}

/// F6 on one entry: renames in place, never replacing an existing entry.
pub fn rename_entry(path: &Path, new_name: &filecraft_model::RawPath) -> Result<PathBuf, FcError> {
    let parent = path.parent().ok_or_else(|| invalid("no parent directory"))?;
    let target = raw_to_path(&filecraft_platform::join(&path_to_raw(parent), new_name)?);
    rename_noreplace(path, &target)?;
    Ok(target)
}

struct NoUi;

impl OpUi for NoUi {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false }
    }
    fn progress(&mut self, _ev: &ProgressEvent) {}
    fn cancelled(&self) -> bool {
        false
    }
}

/// Runs `step` for every source through the operation automaton.
fn run_simple(sources: &[PathBuf], mut step: impl FnMut(&Path) -> Result<(), FcError>) -> Report {
    let empty = Plan { dest_dir: PathBuf::new(), items: Vec::new(), total_bytes: 0 };
    let opts = CopyOptions::default();
    let mut ui = NoUi;
    let mut r = new_runner(&opts, &mut ui, &empty);
    r.go(OpState::Planning);
    r.go(OpState::Ready);
    r.go(OpState::Running);
    for src in sources {
        match step(src) {
            Ok(()) => {
                r.go(OpState::Committing);
                r.report.copied += 1;
                r.go(OpState::Running);
            }
            Err(e) => r.report.failed.push((src.clone(), e)),
        }
    }
    finish(r, false)
}

/// Shift+F8: removes files and directory trees permanently. Symlinks are removed, never
/// followed (`remove_dir_all` does not descend into them). Confirmation is the caller's job.
pub fn delete_permanently(sources: &[PathBuf]) -> Report {
    run_simple(sources, |src| {
        let meta = std::fs::symlink_metadata(src).map_err(|e| io_error(&e, "delete"))?;
        let res = if meta.is_dir() { std::fs::remove_dir_all(src) } else { std::fs::remove_file(src) };
        res.map_err(|e| io_error(&e, "delete"))
    })
}

fn trash_unavailable(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::TrashUnavailable, msg)
}

fn dev_of(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    path.ancestors().find_map(|p| std::fs::symlink_metadata(p).ok()).map(|m| m.dev())
}

/// The mount point of `path`: the highest ancestor on the same device.
fn topdir(path: &Path, dev: u64) -> PathBuf {
    let mut top = path.to_path_buf();
    for p in path.ancestors().skip(1) {
        if dev_of(p) == Some(dev) {
            top = p.to_path_buf();
        } else {
            break;
        }
    }
    top
}

fn ensure_trash_dirs(trash: &Path) -> Result<(), FcError> {
    for sub in ["files", "info"] {
        std::fs::create_dir_all(trash.join(sub)).map_err(|e| trash_unavailable(format!("{}: {e}", trash.display())))?;
    }
    Ok(())
}

/// Picks the trash for `src` (XDG Trash spec): the home trash on its own filesystem, else
/// `$topdir/.Trash/$uid` (sticky, not a symlink) or `$topdir/.Trash-$uid`. Never across devices.
fn trash_for(src: &Path, home_trash: &Path) -> Result<(PathBuf, Option<PathBuf>), FcError> {
    use std::os::unix::fs::PermissionsExt;
    let dev = dev_of(src).ok_or_else(|| trash_unavailable("source vanished"))?;
    if dev_of(home_trash) == Some(dev) {
        ensure_trash_dirs(home_trash)?;
        return Ok((home_trash.to_path_buf(), None));
    }
    let top = topdir(src, dev);
    let uid = filecraft_platform::current_uid();
    let shared = top.join(".Trash");
    if let Ok(m) = std::fs::symlink_metadata(&shared)
        && m.is_dir()
        && m.permissions().mode() & 0o1000 != 0
    {
        let t = shared.join(uid.to_string());
        if ensure_trash_dirs(&t).is_ok() {
            return Ok((t, Some(top)));
        }
    }
    let t = top.join(format!(".Trash-{uid}"));
    ensure_trash_dirs(&t)?;
    let _ = std::fs::set_permissions(&t, std::fs::Permissions::from_mode(0o700));
    Ok((t, Some(top)))
}

/// RFC 2396 percent-encoding of a path's bytes, keeping `/` (XDG `.trashinfo` `Path=`).
fn percent_encode(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"/-_.!~*'()".contains(&b) {
            s.push(char::from(b));
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// `DeletionDate` of a `.trashinfo`: `YYYY-MM-DDThh:mm:ss` in local time, as the XDG Trash
/// spec asks, for `now` (seconds since the epoch) in zone `tz`.
pub fn trash_deletion_date(tz: &filecraft_platform::TimeZone, now: i64) -> String {
    let (y, m, d, hh, mm, ss) = tz.local(now);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
}

fn deletion_date() -> String {
    static ZONE: std::sync::OnceLock<filecraft_platform::TimeZone> = std::sync::OnceLock::new();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    trash_deletion_date(ZONE.get_or_init(filecraft_platform::local_time_zone), now)
}

/// F8: moves each source into the trash. Reserves the name by creating `info/<name>.trashinfo`
/// exclusively, then renames without replacing; an unavailable trash is an error, never a
/// silent permanent delete (FC-FS-06).
pub fn trash(sources: &[PathBuf], home_trash: &Path, journal_dir: Option<&Path>) -> Report {
    let mut journal = match journal_dir.map(|d| Journal::begin(d, "trash")).transpose() {
        Ok(j) => j,
        Err(e) => return run_simple(sources, |_| Err(journal_error(e.clone()))),
    };
    let report = run_simple(sources, |src| {
        let (trash, top) = trash_for(src, home_trash)?;
        let name = src.file_name().ok_or_else(|| invalid("no name"))?.as_bytes();
        let (stem, ext) = split_stem(name);
        let abs = std::fs::canonicalize(src.parent().unwrap_or(Path::new(".")))
            .map_err(|e| io_error(&e, "trash"))?
            .join(src.file_name().unwrap_or_default());
        let shown = match &top {
            Some(t) => abs.strip_prefix(t).map(Path::to_path_buf).unwrap_or(abs.clone()),
            None => abs.clone(),
        };
        let body = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent_encode(path_to_raw(&shown).as_bytes()), deletion_date());
        for n in 1u32..10_000 {
            let candidate = if n == 1 { OsString::from_vec(name.to_vec()) } else { with_middle(stem, &format!(".{n}"), ext) };
            let mut info_name = candidate.clone();
            info_name.push(".trashinfo");
            let info = trash.join("info").join(info_name);
            let file = trash.join("files").join(&candidate);
            if let Some(j) = &mut journal {
                j.trash(src, &info, &file).map_err(journal_error)?;
            }
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&info) {
                Ok(mut f) => {
                    f.write_all(body.as_bytes()).and_then(|()| f.sync_all()).map_err(|e| io_error(&e, "trashinfo"))?;
                    fault("trash.info_written");
                    return match rename_noreplace(src, &file) {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            let _ = std::fs::remove_file(&info);
                            Err(e)
                        }
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(trash_unavailable(format!("{}: {e}", info.display()))),
            }
        }
        Err(trash_unavailable("no free name in the trash"))
    });
    if let Some(j) = journal {
        j.finish();
    }
    report
}
