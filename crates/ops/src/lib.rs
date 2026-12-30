//! Filesystem operations (SPEC §6): F5 copy, F6 move/rename, F7 mkdir, F8 trash, Shift+F8 delete.
//!
//! **Handles only (review P1, D-32).** An operation resolves the directories it was given (the
//! sources' parents, the destination) through its [`Scope`] when it *runs* (in a queue worker
//! too), never earlier; below them it works only with directory handles and single entry
//! names (`openat`/`mkdirat`/`renameat2`/`linkat`/`unlinkat`), never following a symlink. A
//! directory swapped for a symlink after the checks cannot redirect it. Paths are kept only to
//! report and to journal.
//!
//! Every file is streamed into a staging file beside the target, flushed, checked against the
//! source's stamp and only then published: without overwrite by a no-clobber link, with
//! overwrite by an atomic rename while the target is still the file examined, so the original
//! target stays until that commit point (FC-FS-03). Decisions go through [`OpUi`] as
//! frontend-neutral requests (FC-ARC-10). Crash journal and recovery: FC-FS-07.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_model::{
    DecisionOption, DecisionRequest, DecisionResponse, EntryKind, ErrorCode, FcError, Field, FileIdentity, Location, OpState, ProgressEvent, RawPath,
};
use filecraft_platform::{DirChain, DirHandle, EntryNeed, FileStamp, HostScope, Need, Scope, io_error, path_to_raw, raw_to_path};

mod journal;
pub mod rename;
use journal::journal_error;
#[cfg(feature = "fault-injection")]
pub use journal::race;
pub use journal::{Journal, RecoveryReport, WRITE_STAGE, fault, recover};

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

#[derive(Clone)]
pub struct CopyOptions {
    pub policy: CollisionPolicy,
    /// Modification times closer than this count as equal (FAT and network filesystems).
    pub mtime_tolerance_ns: i128,
    /// Where the crash journal goes (FC-FS-07); `None` = no journal.
    pub journal_dir: Option<PathBuf>,
    /// FC-FS-09 direct write (no staging, no guarantees): only by explicit human choice.
    pub direct: bool,
    /// Symbolic links are never created (a restricted scope implies it).
    pub no_symlinks: bool,
    /// How the operation reaches the filesystem when it runs (review P1).
    pub scope: Arc<dyn Scope>,
}

impl Default for CopyOptions {
    fn default() -> Self {
        CopyOptions {
            policy: CollisionPolicy::Ask,
            mtime_tolerance_ns: 2_000_000_000,
            journal_dir: None,
            direct: false,
            no_symlinks: false,
            scope: Arc::new(HostScope),
        }
    }
}

impl CopyOptions {
    fn no_links(&self) -> bool {
        self.no_symlinks || self.scope.restricted()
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

fn item_kind(k: EntryKind) -> ItemKind {
    match k {
        EntryKind::Dir => ItemKind::Dir,
        EntryKind::File => ItemKind::File,
        EntryKind::Symlink => ItemKind::Symlink,
        EntryKind::Other => ItemKind::Special,
    }
}

/// A top-level source: where it is (host path, for reports and the journal) and under which
/// name it arrives.
#[derive(Clone, Debug)]
struct Top {
    src: PathBuf,
    dest_name: RawPath,
}

/// One entry of the plan: below top source `top`, at the components `sub`.
#[derive(Clone, Debug)]
struct Item {
    top: usize,
    sub: Vec<RawPath>,
    kind: ItemKind,
    size: u64,
    mode: u32,
    mtime_ns: Option<i128>,
}

/// An immutable copy plan (FC-MOD-04): what will be copied where. It holds names, not open
/// directories: the operation opens everything again, through its scope, when it runs.
#[derive(Debug)]
pub struct Plan {
    dest_dir: PathBuf,
    tops: Vec<Top>,
    /// How the sources are reached when the plan runs (copy: read; a move across filesystems:
    /// change).
    need: EntryNeed,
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

    fn src_path(&self, item: &Item) -> PathBuf {
        let mut p = self.tops[item.top].src.clone();
        for c in &item.sub {
            p.push(raw_to_path(c));
        }
        p
    }

    /// Components below the top source's parent: the source's own name, then `sub`.
    fn src_comps(&self, item: &Item) -> Vec<RawPath> {
        let top = &self.tops[item.top].src;
        let name = top.file_name().map(|n| RawPath::from_bytes(n.as_bytes().to_vec())).unwrap_or_else(|| RawPath::from_bytes(Vec::new()));
        std::iter::once(name).chain(item.sub.iter().cloned()).collect()
    }

    /// Components below the destination: the arriving name, then `sub`.
    fn dest_comps(&self, item: &Item) -> Vec<RawPath> {
        std::iter::once(self.tops[item.top].dest_name.clone()).chain(item.sub.iter().cloned()).collect()
    }
}

#[derive(Debug)]
pub struct Report {
    pub state: OpState,
    pub copied: u64,
    pub skipped: u64,
    pub failed: Vec<(PathBuf, FcError)>,
    /// Failures of items that are not host paths (a sandbox, FC.08), by location.
    pub located: Vec<(Location, FcError)>,
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn name_of(path: &Path) -> Result<RawPath, FcError> {
    path.file_name().map(|n| RawPath::from_bytes(n.as_bytes().to_vec())).ok_or_else(|| invalid("source has no name"))
}

fn host_join(base: &Path, comps: &[RawPath]) -> PathBuf {
    let mut p = base.to_path_buf();
    for c in comps {
        p.push(raw_to_path(c));
    }
    p
}

fn known<T: Copy>(f: &Field<T>) -> Option<T> {
    match f {
        Field::Known(v) => Some(*v),
        _ => None,
    }
}

/// Plans copying `sources` into `dest_dir` (unrestricted session).
pub fn plan_copy(sources: &[PathBuf], dest_dir: &Path) -> Result<Plan, FcError> {
    plan_copy_in(&HostScope, sources, dest_dir)
}

/// Plans copying `sources` into `dest_dir` through `scope`. Symlinks are never followed;
/// copying a directory into itself, or into the directory it is in, is refused here, before
/// anything changes (by directory identity, not by path text).
pub fn plan_copy_in(scope: &dyn Scope, sources: &[PathBuf], dest_dir: &Path) -> Result<Plan, FcError> {
    let tops = sources.iter().map(|s| Ok(Top { src: s.clone(), dest_name: name_of(s)? })).collect::<Result<Vec<_>, FcError>>()?;
    plan_tops(scope, tops, dest_dir, EntryNeed::Read)
}

fn plan_tops(scope: &dyn Scope, tops: Vec<Top>, dest_dir: &Path, need: EntryNeed) -> Result<Plan, FcError> {
    let dest = scope.dir(&path_to_raw(dest_dir), Need::Write)?;
    let dest_id = dest.identity()?;
    let mut items = Vec::new();
    let mut total_bytes = 0u64;
    for (i, top) in tops.iter().enumerate() {
        let (parent, name) = scope.entry(&path_to_raw(&top.src), need)?;
        if parent.identity()? == dest_id {
            return Err(invalid("source and destination are the same directory"));
        }
        let e = parent.entry(&name)?;
        walk(Arc::new(parent), name, i, Vec::new(), &e, dest_id, &mut items, &mut total_bytes)?;
    }
    Ok(Plan { dest_dir: dest_dir.to_path_buf(), tops, need, items, total_bytes })
}

/// Adds an entry and, for a directory, its tree in pre-order (children sorted), through handles.
#[allow(clippy::too_many_arguments)]
fn walk(
    parent: Arc<DirHandle>,
    name: RawPath,
    top: usize,
    sub: Vec<RawPath>,
    entry: &filecraft_model::Entry,
    dest_id: FileIdentity,
    items: &mut Vec<Item>,
    total_bytes: &mut u64,
) -> Result<(), FcError> {
    let mut stack = vec![(parent, name, sub, entry.clone())];
    while let Some((parent, name, sub, e)) = stack.pop() {
        let kind = item_kind(e.kind);
        let size = if kind == ItemKind::File { known(&e.size).unwrap_or(0) } else { 0 };
        *total_bytes = total_bytes.saturating_add(size);
        items.push(Item { top, sub: sub.clone(), kind, size, mode: known(&e.mode).unwrap_or(0o755), mtime_ns: known(&e.modified_ns) });
        if kind == ItemKind::Dir {
            let dir = parent.open_dir_nofollow(&name)?;
            if dir.identity()? == dest_id {
                return Err(invalid("cannot copy a directory into itself"));
            }
            let dir = Arc::new(dir);
            let mut children = dir.list()?;
            children.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
            for c in children.into_iter().rev() {
                let mut s = sub.clone();
                s.push(c.name.clone());
                stack.push((dir.clone(), c.name.clone(), s, c));
            }
        }
    }
    Ok(())
}

/// `F7`: creates one directory (unrestricted session); never replaces anything.
pub fn mkdir(path: &Path) -> Result<(), FcError> {
    mkdir_in(&HostScope, path)
}

/// `F7` through `scope`: the new name is created beneath its parent's handle.
pub fn mkdir_in(scope: &dyn Scope, path: &Path) -> Result<(), FcError> {
    let (dir, name) = scope.entry(&path_to_raw(path), EntryNeed::New)?;
    dir.create_dir(&name, 0o777)
}

/// Splits a name into stem and extension at the first `.` that is not the leading one, on raw
/// bytes: names need not be UTF-8 and stay byte-exact (review B5).
fn split_stem(name: &[u8]) -> (&[u8], &[u8]) {
    match name.iter().skip(1).position(|&b| b == b'.') {
        Some(i) => name.split_at(i + 1),
        None => (name, b""),
    }
}

/// `stem` + `middle` + `ext` as a name (bytes, never re-encoded).
fn with_middle(stem: &[u8], middle: &str, ext: &[u8]) -> RawPath {
    RawPath::from_bytes([stem, middle.as_bytes(), ext].concat())
}

/// `name (2).ext`, `name (3).ext`, … (or `name (old).ext`, `name (old 2).ext`, …): the first
/// name that does not exist in `dir`. Byte-exact for any name.
fn free_name(dir: &DirHandle, name: &RawPath, old: bool) -> RawPath {
    let (stem, ext) = split_stem(name.as_bytes());
    (1u64..10_000)
        .map(|n| match (old, n) {
            (true, 1) => with_middle(stem, " (old)", ext),
            (true, n) => with_middle(stem, &format!(" (old {n})"), ext),
            (false, n) => with_middle(stem, &format!(" ({})", n + 1), ext),
        })
        .find(|candidate| !dir.exists(candidate))
        .unwrap_or_else(|| name.clone())
}

fn host_with_name(path: &Path, name: &RawPath) -> PathBuf {
    path.with_file_name(OsString::from_vec(name.as_bytes().to_vec()))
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
    journal: JournalSlot,
    /// What the journal is for (its first record).
    kind: &'static str,
    /// Bytes on the journal's own disk that belong to the data being copied (D-50).
    keep_free: u64,
    staged_dirs: std::collections::BTreeSet<PathBuf>,
}

/// The crash journal is written only when there is something to record, so a plain rename on
/// one disk needs no space (D-50).
enum JournalSlot {
    /// None configured, or its disk is full: the operation goes on unrecorded.
    Off,
    /// Configured, nothing recorded yet.
    Ready(PathBuf),
    Open(Journal),
    /// Its disk filled up on the way: kept until the operation ends, not written any more.
    Full(Journal),
}

enum ItemOutcome {
    /// Done; the name it arrived under (differs from the planned one after "rename copy").
    Done(RawPath),
    Skipped,
    Cancelled,
}

/// Where one entry is: its directory (a handle) and its name.
struct At<'a> {
    dir: &'a DirHandle,
    name: &'a RawPath,
}

impl Runner<'_> {
    fn go(&mut self, to: OpState) {
        // The automaton is part of the contract; an illegal edge here is a bug.
        self.state = self.state.transition(to).unwrap_or_else(|e| panic!("operation automaton: {e}"));
    }

    /// Writes a journal record before an irreversible step; no journal, no step. The one
    /// exception is a full disk under the journal (D-50): copies are staged and synced and a
    /// source is removed only after its copy arrived, so a crash then loses nothing; it can
    /// only leave a staging file or a "renamed existing" entry behind.
    fn jrec(&mut self, f: impl FnOnce(&mut Journal) -> Result<(), FcError>) -> Result<(), FcError> {
        if let JournalSlot::Ready(dir) = &self.journal {
            let opened = if journal::has_room(dir, self.keep_free) { Journal::begin(dir, self.kind).map(Some) } else { Ok(None) };
            self.journal = match opened {
                Ok(Some(j)) => JournalSlot::Open(j),
                Ok(None) => JournalSlot::Off,
                Err(e) if journal::disk_full(&e) => JournalSlot::Off,
                Err(e) => return Err(journal_error(e)),
            };
        }
        let JournalSlot::Open(j) = &mut self.journal else { return Ok(()) };
        match f(j) {
            Ok(()) => Ok(()),
            Err(e) if journal::disk_full(&e) => {
                if let JournalSlot::Open(j) = std::mem::replace(&mut self.journal, JournalSlot::Off) {
                    self.journal = JournalSlot::Full(j);
                }
                Ok(())
            }
            Err(e) => Err(journal_error(e)),
        }
    }

    /// `bytes` are about to be copied into `dest`: on the journal's own disk they come first.
    fn reserve_for_copy(&mut self, bytes: u64, dest: &Path) {
        if let JournalSlot::Ready(dir) = &self.journal {
            self.keep_free = if dev_of(dir) == dev_of(dest) { bytes } else { 0 };
        }
    }

    fn note_staging(&mut self, target: &Path) -> Result<(), FcError> {
        let dir = target.parent().unwrap_or(Path::new(".")).to_path_buf();
        if !matches!(self.journal, JournalSlot::Off) && self.staged_dirs.insert(dir.clone()) {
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
                    "The target already exists.\nsource: {} B, modified {} s\ntarget: {} B, modified {} s\nnewer: {newer}",
                    f.src.size,
                    f.src.mtime_ns / 1_000_000_000,
                    f.dst.size,
                    f.dst.mtime_ns / 1_000_000_000,
                )
            }
            None => "The target already exists.".to_owned(),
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

    /// Copies one regular file `src` to `dst`. `overwrite`: the identity of the existing target
    /// examined at the collision check, which is to be replaced (`None`: it must not exist).
    fn copy_file(&mut self, src: At<'_>, dst: At<'_>, overwrite: Option<FileIdentity>, dst_host: &Path) -> Result<ItemOutcome, FcError> {
        self.note_staging(dst_host)?;
        let (mut file, stamp) = src.dir.open_file_stamped(src.name)?;
        let mode = stamp.mode & 0o7777;
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(u64::try_from(stamp.mtime_ns).unwrap_or(0));
        let mut cancelled = false;
        let direct = self.opts.direct;
        let mut write = |out: &mut std::fs::File| -> Result<(), FcError> {
            let mut buf = vec![0u8; CHUNK.min(usize::try_from(stamp.size).unwrap_or(CHUNK).max(1))];
            loop {
                let n = file.read(&mut buf).map_err(|e| io_error(&e, "read source"))?;
                if n == 0 {
                    break;
                }
                if self.checkpoint() {
                    cancelled = true;
                    return Err(FcError::new(ErrorCode::InvalidTransition, "cancelled"));
                }
                out.write_all(&buf[..n]).map_err(|e| io_error(&e, "write"))?;
                self.done_bytes += n as u64;
                self.progress();
            }
            fault("copy.staged");
            out.set_permissions(<std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode)).map_err(|e| io_error(&e, "chmod"))?;
            out.set_modified(mtime).map_err(|e| io_error(&e, "set time"))?;
            Ok(())
        };
        // Right before publishing: the source must still be what we read (FC-FS-03).
        let mut changed = false;
        let mut check = || -> Result<(), FcError> {
            match src.dir.stamp(src.name) {
                Ok(Some(now)) if now == stamp => Ok(()),
                _ => {
                    changed = true;
                    Err(FcError::new(ErrorCode::StaleGeneration, "source changed during copy; not published"))
                }
            }
        };
        let result = if direct {
            // FC-FS-09: straight into the target, no staging and no guarantees. Even here: never
            // through a symlink, never a file swapped in after the check, and never removing a
            // file this copy did not create (review B2).
            fault("copy.direct.before_open");
            let mut out = match overwrite {
                Some(examined) => dst.dir.open_for_overwrite(dst.name, examined)?,
                None => dst.dir.create_file(dst.name, 0o600)?,
            };
            let ours = out.metadata().ok().map(|m| {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino())
            });
            let res = write(&mut out).and_then(|()| out.sync_all().map_err(|e| io_error(&e, "fsync")));
            if res.is_err() && overwrite.is_none() {
                // Best effort, no half-written new file; only while the name still holds ours.
                if let (Some(ours), Ok(Some(now))) = (ours, dst.dir.stamp(dst.name))
                    && (now.dev, now.ino) == ours
                {
                    let _ = dst.dir.unlink(dst.name);
                }
            }
            res
        } else {
            fault("copy.before_publish");
            dst.dir.publish(dst.name, overwrite, 0o600, &mut write, &mut check)
        };
        match result {
            Ok(()) => Ok(ItemOutcome::Done(dst.name.clone())),
            Err(_) if cancelled => Ok(ItemOutcome::Cancelled),
            Err(_) if changed => Err(FcError::new(ErrorCode::StaleGeneration, "source changed during copy; not published")),
            Err(e) => Err(e),
        }
    }

    fn copy_item(&mut self, item: &Item, src: At<'_>, dst: At<'_>, dst_host: &Path) -> Result<ItemOutcome, FcError> {
        let mut aside_of: Option<PathBuf> = None;
        let outcome = self.copy_item_inner(item, src, dst, dst_host, &mut aside_of);
        if let (Ok(ItemOutcome::Done(_)), Some(orig)) = (&outcome, &aside_of) {
            self.jrec(|j| j.aside_done(orig))?;
        }
        outcome
    }

    fn copy_item_inner(
        &mut self,
        item: &Item,
        src: At<'_>,
        dst: At<'_>,
        dst_host: &Path,
        aside_of: &mut Option<PathBuf>,
    ) -> Result<ItemOutcome, FcError> {
        let mut target = dst.name.clone();
        let mut overwrite = None;
        if let Some(existing) = dst.dir.stamp(dst.name)? {
            let existing_kind = filecraft_platform::kind_of_mode(existing.mode);
            if item.kind == ItemKind::Dir && existing_kind == EntryKind::Dir {
                return Ok(ItemOutcome::Done(target)); // merge into the existing directory
            }
            let facts = if item.kind == ItemKind::File && existing_kind == EntryKind::File {
                let s = src.dir.stamp(src.name)?.ok_or_else(|| FcError::new(ErrorCode::NotFound, "source vanished"))?;
                Some(Facts { src: s, dst: existing, tolerance: self.opts.mtime_tolerance_ns })
            } else {
                None
            };
            match self.resolve(dst_host, facts.as_ref()) {
                Action::Cancel => return Ok(ItemOutcome::Cancelled),
                Action::Skip => return Ok(ItemOutcome::Skipped),
                Action::Undecided => {
                    return Err(FcError::new(ErrorCode::AlreadyExists, "the target exists").at_local(path_to_raw(dst_host).as_bytes()));
                }
                Action::Rename => target = free_name(dst.dir, dst.name, false),
                Action::RenameExisting => {
                    let aside = free_name(dst.dir, dst.name, true);
                    self.jrec(|j| j.aside(dst_host, &host_with_name(dst_host, &aside)))?;
                    dst.dir.rename(dst.name, dst.dir, &aside, false)?;
                    fault("copy.renamed_existing");
                    *aside_of = Some(dst_host.to_path_buf());
                }
                Action::Overwrite => {
                    if item.kind != ItemKind::File || existing_kind != EntryKind::File {
                        return Err(FcError::new(ErrorCode::AlreadyExists, "only a file can overwrite a file"));
                    }
                    overwrite = Some(FileIdentity { dev: existing.dev, ino: existing.ino });
                }
            }
        }
        let at = At { dir: dst.dir, name: &target };
        match item.kind {
            ItemKind::Dir => dst.dir.create_dir(&target, 0o777).map(|()| ItemOutcome::Done(target.clone())),
            ItemKind::File => self.copy_file(src, at, overwrite, &host_with_name(dst_host, &target)),
            ItemKind::Symlink if self.opts.no_links() => {
                Err(FcError::new(ErrorCode::PolicyDenied, "symbolic links are not copied in a restricted session"))
            }
            ItemKind::Symlink => {
                let link = src.dir.read_link(src.name)?;
                dst.dir.symlink(&link, &target).map(|()| ItemOutcome::Done(target.clone()))
            }
            ItemKind::Special => Err(FcError::new(ErrorCode::PolicyDenied, "special files (sockets, FIFOs, devices) are not copied")),
        }
    }
}

/// A directory opened for an operation and an entry name in it.
type Opened = (Arc<DirHandle>, RawPath);

/// Runs a plan. Every item ends as copied, skipped or failed; the report's state follows the
/// operation automaton (SPEC §6.1). Everything is opened again through the scope here.
pub fn run_copy(plan: &Plan, opts: &CopyOptions, ui: &mut dyn OpUi) -> Report {
    let mut r = new_runner(opts, ui, plan);
    let dest = match opts.scope.dir(&path_to_raw(&plan.dest_dir), Need::Write) {
        Ok(d) => Arc::new(d),
        Err(e) => return fail_at_start(r, plan.dest_dir.clone(), e),
    };
    if let Err(e) = preflight(plan, opts, &dest) {
        return fail_at_start(r, plan.dest_dir.clone(), e);
    }
    r.reserve_for_copy(plan.total_bytes, &plan.dest_dir);
    r.go(OpState::Planning);
    r.go(OpState::Ready);
    let mut cancelled = r.ui.cancelled();
    if !cancelled {
        r.go(OpState::Running);
    }
    // The top sources' parents, opened through the scope now (`None`: failed, reported once).
    let mut tops: Vec<Option<Option<Opened>>> = vec![None; plan.tops.len()];
    let mut dchain = DirChain::new(dest.clone());
    let mut schain: Option<(usize, DirChain)> = None;
    let mut skipped_dirs: Vec<Vec<RawPath>> = Vec::new();
    // Planned destination prefixes that arrived under another name ("rename copy" of a directory).
    let mut renamed: Vec<(Vec<RawPath>, RawPath)> = Vec::new();
    // Directory modes and times are applied after their contents (a read-only source directory
    // must not block copying into its copy).
    let mut dir_meta: Vec<(Vec<RawPath>, u32, Option<i128>)> = Vec::new();
    for item in &plan.items {
        if cancelled || r.checkpoint() {
            cancelled = true;
            break;
        }
        let planned = plan.dest_comps(item);
        if skipped_dirs.iter().any(|d| planned.starts_with(d) && planned.len() > d.len()) {
            continue;
        }
        let src_host = plan.src_path(item);
        let top = match &tops[item.top] {
            Some(t) => t.clone(),
            None => {
                let t = match opts.scope.entry(&path_to_raw(&plan.tops[item.top].src), plan.need) {
                    Ok((d, n)) => Some((Arc::new(d), n)),
                    Err(e) => {
                        r.report.failed.push((plan.tops[item.top].src.clone(), e));
                        None
                    }
                };
                tops[item.top] = Some(t.clone());
                t
            }
        };
        let Some((top_parent, _)) = top else { continue };
        let mut dcomps = planned.clone();
        for (from, to) in &renamed {
            if dcomps.starts_with(from) {
                dcomps[from.len() - 1] = to.clone();
            }
        }
        let dst_host = host_join(&plan.dest_dir, &dcomps);
        let scomps = plan.src_comps(item);
        if schain.as_ref().is_none_or(|(t, _)| *t != item.top) {
            schain = Some((item.top, DirChain::new(top_parent)));
        }
        let Some((_, chain)) = schain.as_mut() else { continue };
        let (Some((sname, sparent)), Some((dname, dparent))) = (scomps.split_last(), dcomps.split_last()) else { continue };
        let (sname, sparent, dname, dparent) = (sname.clone(), sparent.to_vec(), dname.clone(), dparent.to_vec());
        let dirs = chain.at(&sparent, false).and_then(|s| dchain.at(&dparent, false).map(|d| (s, d)));
        let outcome = match dirs {
            Ok((sdir, ddir)) => r.copy_item(item, At { dir: &sdir, name: &sname }, At { dir: &ddir, name: &dname }, &dst_host),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(ItemOutcome::Done(arrived)) => {
                if item.kind == ItemKind::Dir {
                    if arrived != dname {
                        renamed.push((planned.clone(), arrived.clone()));
                    }
                    let mut at = dparent.clone();
                    at.push(arrived);
                    dir_meta.push((at, item.mode, item.mtime_ns));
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
                    skipped_dirs.push(planned);
                }
            }
            Ok(ItemOutcome::Cancelled) => {
                cancelled = true;
                break;
            }
            Err(e) => {
                if item.kind == ItemKind::Dir {
                    skipped_dirs.push(planned);
                }
                r.report.failed.push((src_host, e));
            }
        }
    }
    for (comps, mode, mtime) in dir_meta.iter().rev() {
        if let Ok(d) = dchain.at(comps, false) {
            let _ = d.set_mode_and_mtime(*mode, *mtime);
        }
    }
    finish(r, cancelled)
}

fn fail_at_start(mut r: Runner<'_>, at: PathBuf, e: FcError) -> Report {
    r.report.failed.push((at, e));
    r.go(OpState::Planning);
    r.go(OpState::Failed);
    r.report.state = r.state;
    r.report
}

/// Free space check before anything is written (FC-FS-03/09). The safe path needs the full size
/// (staging next to an existing target); a direct overwrite reuses the target's space. The
/// refusal says whether a direct write would fit (`direct_possible`), so that a frontend offers
/// it only when it helps.
fn preflight(plan: &Plan, opts: &CopyOptions, dest: &Arc<DirHandle>) -> Result<(), FcError> {
    let free = dest.free_bytes()?;
    if plan.total_bytes <= free {
        return Ok(());
    }
    let direct_needed = direct_needed(plan, opts, dest);
    let needed = if opts.direct { direct_needed } else { plan.total_bytes };
    if needed > free {
        return Err(FcError::new(ErrorCode::InsufficientSpace, format!("the copy needs {needed} B, the destination has {free} B free"))
            .with_details(serde_json::json!({"needed": needed, "free": free, "direct_possible": !opts.direct && direct_needed <= free})));
    }
    Ok(())
}

/// What a direct write needs: existing files that may be overwritten give their space.
fn direct_needed(plan: &Plan, opts: &CopyOptions, dest: &Arc<DirHandle>) -> u64 {
    let mut needed = plan.total_bytes;
    let overwrites =
        !matches!(opts.policy, CollisionPolicy::Fail | CollisionPolicy::Skip | CollisionPolicy::Rename | CollisionPolicy::RenameExisting);
    if overwrites {
        let mut chain = DirChain::new(dest.clone());
        for item in plan.items.iter().filter(|i| i.kind == ItemKind::File) {
            let comps = plan.dest_comps(item);
            if let Some((name, parent)) = comps.split_last()
                && let Ok(dir) = chain.at(parent, false)
                && let Ok(Some(s)) = dir.stamp(name)
                && filecraft_platform::kind_of_mode(s.mode) == EntryKind::File
            {
                needed = needed.saturating_sub(s.size.min(item.size));
            }
        }
    }
    needed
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
        report: Report { state: OpState::Queued, copied: 0, skipped: 0, failed: Vec::new(), located: Vec::new() },
        journal: opts.journal_dir.clone().map_or(JournalSlot::Off, JournalSlot::Ready),
        kind: "copy",
        keep_free: 0,
        staged_dirs: std::collections::BTreeSet::new(),
    }
}

fn finish(mut r: Runner<'_>, cancelled: bool) -> Report {
    if let JournalSlot::Open(j) | JournalSlot::Full(j) = std::mem::replace(&mut r.journal, JournalSlot::Off) {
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

/// One entry to move: the source, resolved through the scope when the move runs, and the
/// directory it goes to.
struct MoveSource {
    src: PathBuf,
    dir: Arc<DirHandle>,
    name: RawPath,
    dest: Arc<DirHandle>,
    dest_dir: PathBuf,
}

/// The work of a move, the next step last. A directory that meets a directory of the same name
/// becomes its entries and, after them, its own end (D-54).
enum MoveStep {
    Entry(MoveSource),
    /// The entries of this directory were merged: it goes when nothing stayed in it.
    Merged(MoveSource),
}

/// The entries of the directory `ms` as moves into the existing directory of the same name.
fn merge_entries(ms: &MoveSource) -> Result<Vec<MoveSource>, FcError> {
    let from = Arc::new(ms.dir.open_dir_nofollow(&ms.name)?);
    let into = Arc::new(ms.dest.open_dir_nofollow(&ms.name)?);
    if from.identity()? == into.identity()? {
        return Err(invalid("source and destination are the same directory"));
    }
    let mut names: Vec<RawPath> = from.list()?.into_iter().map(|e| e.name).collect();
    // `x/x` moved up into `x` merges its own `x` into itself: only once the rest has left it, or
    // entries still waiting here would look like ones to be overwritten.
    names.sort_by(|a, b| (*a == ms.name, a.as_bytes()).cmp(&(*b == ms.name, b.as_bytes())));
    let dest_dir = ms.dest_dir.join(raw_to_path(&ms.name));
    Ok(names
        .into_iter()
        .map(|name| MoveSource { src: ms.src.join(raw_to_path(&name)), dir: from.clone(), name, dest: into.clone(), dest_dir: dest_dir.clone() })
        .collect())
}

/// F6: moves `sources` into `dest_dir`. On one filesystem each top-level item is renamed
/// without replacing anything (identity kept); across filesystems it is copied with the same
/// verified publish as F5 and the source is removed only after its whole copy succeeded
/// (FC-FS-04). A directory merges into an existing one like in F5 (D-54). Other collisions follow
/// [`CopyOptions::policy`]. Every directory is opened through
/// `opts.scope` here, when the move runs.
pub fn run_move(sources: &[PathBuf], dest_dir: &Path, opts: &CopyOptions, ui: &mut dyn OpUi) -> Result<Report, FcError> {
    let dest = Arc::new(opts.scope.dir(&path_to_raw(dest_dir), Need::Write)?);
    let dest_id = dest.identity()?;
    // Validation before any change (the kernel also refuses a directory into itself).
    // fs-audit: allow (preflight message only)
    let dest_real = std::fs::canonicalize(dest_dir).ok();
    let mut resolved = Vec::new();
    for src in sources {
        let (dir, name) = opts.scope.entry(&path_to_raw(src), EntryNeed::Change)?;
        if dir.identity()? == dest_id {
            return Err(invalid("source and destination are the same directory"));
        }
        // fs-audit: allow (preflight)
        if let (Some(d), Ok(s)) = (&dest_real, std::fs::canonicalize(src))
            && d.starts_with(&s)
        {
            return Err(invalid("cannot move a directory into itself"));
        }
        resolved.push(MoveStep::Entry(MoveSource {
            src: src.clone(),
            dir: Arc::new(dir),
            name,
            dest: dest.clone(),
            dest_dir: dest_dir.to_path_buf(),
        }));
    }
    let empty = Plan { dest_dir: dest_dir.to_path_buf(), tops: Vec::new(), need: EntryNeed::Change, items: Vec::new(), total_bytes: 0 };
    let mut r = new_runner(opts, ui, &empty);
    r.total_items = sources.len() as u64;
    r.kind = "move";
    r.go(OpState::Planning);
    r.go(OpState::Ready);
    let mut cancelled = r.ui.cancelled();
    if !cancelled {
        r.go(OpState::Running);
    }
    // Every item ends as moved, skipped or failed: an error about one source never aborts the
    // operation after others already moved (truthful Partial, journal closed; review B4).
    resolved.reverse();
    while let Some(step) = resolved.pop() {
        if cancelled || r.checkpoint() {
            cancelled = true;
            break;
        }
        let ms = match step {
            MoveStep::Entry(ms) => ms,
            MoveStep::Merged(ms) => {
                match ms.dir.remove_empty_dir(&ms.name) {
                    Ok(true) => r.report.copied += 1,
                    Ok(false) => {} // what was skipped or failed is still there
                    Err(e) => r.report.failed.push((ms.src, e)),
                }
                r.done_items += 1;
                r.progress();
                continue;
            }
        };
        let (dest, dest_dir) = (ms.dest.clone(), ms.dest_dir.as_path());
        let src = &ms.src;
        let dst = dest_dir.join(raw_to_path(&ms.name));
        let mut target = ms.name.clone();
        let mut replace = None;
        // The existing target set aside by "rename existing" (journaled like F5 does).
        let mut aside: Option<RawPath> = None;
        let existing = match dest.stamp(&ms.name) {
            Ok(e) => e,
            Err(e) => {
                r.report.failed.push((src.clone(), e));
                continue;
            }
        };
        if let Some(existing) = existing {
            let src_stamp = match ms.dir.stamp(&ms.name) {
                Ok(Some(s)) => s,
                Ok(None) => {
                    r.report.failed.push((src.clone(), FcError::new(ErrorCode::NotFound, "source: no such file or directory")));
                    continue;
                }
                Err(e) => {
                    r.report.failed.push((src.clone(), e));
                    continue;
                }
            };
            let both = |k| filecraft_platform::kind_of_mode(src_stamp.mode) == k && filecraft_platform::kind_of_mode(existing.mode) == k;
            if both(EntryKind::Dir) {
                match merge_entries(&ms) {
                    Ok(entries) => {
                        r.total_items += entries.len() as u64;
                        resolved.push(MoveStep::Merged(ms));
                        resolved.extend(entries.into_iter().rev().map(MoveStep::Entry));
                    }
                    Err(e) => r.report.failed.push((ms.src, e)),
                }
                continue;
            }
            let files = both(EntryKind::File);
            let facts = files.then_some(Facts { src: src_stamp, dst: existing, tolerance: opts.mtime_tolerance_ns });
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
                    r.report
                        .failed
                        .push((src.clone(), FcError::new(ErrorCode::AlreadyExists, "the target exists").at_local(path_to_raw(&dst).as_bytes())));
                    continue;
                }
                Action::Rename => target = free_name(&dest, &ms.name, false),
                Action::RenameExisting => {
                    let to = free_name(&dest, &ms.name, true);
                    if let Err(e) = r.jrec(|j| j.aside(&dst, &host_with_name(&dst, &to))) {
                        r.report.failed.push((src.clone(), e));
                        continue;
                    }
                    if let Err(e) = dest.rename(&ms.name, &dest, &to, false) {
                        r.report.failed.push((src.clone(), e));
                        continue;
                    }
                    fault("move.renamed_existing");
                    aside = Some(to);
                }
                Action::Overwrite => {
                    if !files {
                        r.report.failed.push((src.clone(), FcError::new(ErrorCode::AlreadyExists, "only a file can overwrite a file")));
                        continue;
                    }
                    replace = Some(FileIdentity { dev: existing.dev, ino: existing.ino });
                }
            }
        }
        let renamed = match replace {
            // Replace only the file examined at the collision check.
            Some(examined) => match dest.stamp(&target) {
                Ok(Some(now)) if (FileIdentity { dev: now.dev, ino: now.ino }) == examined => ms.dir.rename(&ms.name, &dest, &target, true),
                Ok(_) => Err(FcError::new(ErrorCode::StaleGeneration, "the target was replaced after it was checked; not overwritten")),
                Err(e) => Err(e),
            },
            None => ms.dir.rename(&ms.name, &dest, &target, false),
        };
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
            Err(e) if e.code == ErrorCode::CrossDevice => match move_across_devices(&mut r, &ms, &target, replace.is_some(), dest_dir, opts) {
                XdevOutcome::Moved => true,
                XdevOutcome::NotMoved => false,
                XdevOutcome::Cancelled => {
                    restore_aside(&mut r, &dest, aside.as_ref(), &ms.name, &dst);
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
            restore_aside(&mut r, &dest, aside.as_ref(), &ms.name, &dst);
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
/// publish of F5, the source removed (through its handle) only after the whole copy arrived.
/// Failures go to the report.
fn move_across_devices(r: &mut Runner<'_>, ms: &MoveSource, target: &RawPath, replace: bool, dest_dir: &Path, opts: &CopyOptions) -> XdevOutcome {
    let src = &ms.src;
    let target_host = dest_dir.join(raw_to_path(target));
    let fail = |r: &mut Runner<'_>, e: FcError| {
        r.report.failed.push((src.clone(), e));
        XdevOutcome::NotMoved
    };
    let policy = if replace { CollisionPolicy::Overwrite } else { CollisionPolicy::Fail };
    let sub_opts = CopyOptions { policy, ..opts.clone() };
    let sub = match plan_tops(&*opts.scope, vec![Top { src: src.clone(), dest_name: target.clone() }], dest_dir, EntryNeed::Change) {
        Ok(p) => p,
        Err(e) => return fail(r, e),
    };
    r.reserve_for_copy(sub.total_bytes, dest_dir);
    if let Err(e) = r.jrec(|j| j.xdev("xdev", src, &target_host)) {
        return fail(r, e);
    }
    let sub_report = run_copy(&sub, &sub_opts, &mut *r.ui);
    r.report.copied += sub_report.copied;
    r.report.skipped += sub_report.skipped;
    match sub_report.state {
        OpState::Completed => {
            if let Err(e) = r.jrec(|j| j.xdev("xdev_copied", src, &target_host)) {
                return fail(r, e);
            }
            fault("move.xdev_copied");
            match ms.dir.remove_tree(&ms.name) {
                Ok(()) => {
                    let _ = r.jrec(|j| j.xdev("xdev_removed", src, &target_host));
                }
                // The copy is complete at the target; only the source stays behind.
                Err(e) => r.report.failed.push((src.clone(), FcError::new(e.code, format!("remove source after copy: {}", e.message)))),
            }
            XdevOutcome::Moved
        }
        OpState::Cancelled | OpState::Cancelling => XdevOutcome::Cancelled,
        _ => {
            // Refused before it started (no space): that is about this source, not the directory.
            r.report.failed.extend(sub_report.failed.into_iter().map(|(p, e)| (if p == dest_dir { src.clone() } else { p }, e)));
            XdevOutcome::NotMoved
        }
    }
}

/// The item did not arrive: the existing target set aside goes back under its name, never over
/// anything that appeared there meanwhile (then it stays aside and the report says where).
fn restore_aside(r: &mut Runner<'_>, dest: &DirHandle, aside: Option<&RawPath>, name: &RawPath, original: &Path) {
    let Some(aside) = aside else { return };
    match dest.rename(aside, dest, name, false) {
        Ok(()) => {
            let _ = r.jrec(|j| j.aside_done(original));
        }
        Err(e) => r.report.failed.push((
            original.to_path_buf(),
            FcError::new(e.code, format!("the existing entry could not be put back; it stays as \"{}\"", aside.display_lossy()))
                .at_local(path_to_raw(original).as_bytes()),
        )),
    }
}

/// Shift+F6 on one entry (unrestricted session): renames in place, never replacing anything.
pub fn rename_entry(path: &Path, new_name: &RawPath) -> Result<PathBuf, FcError> {
    rename_entry_in(&HostScope, path, new_name)
}

/// Shift+F6 through `scope`: both names in the one directory opened for the source.
pub fn rename_entry_in(scope: &dyn Scope, path: &Path, new_name: &RawPath) -> Result<PathBuf, FcError> {
    let parent = path.parent().ok_or_else(|| invalid("no parent directory"))?;
    let target = raw_to_path(&filecraft_platform::join(&path_to_raw(parent), new_name)?);
    let (dir, name) = scope.entry(&path_to_raw(path), EntryNeed::Change)?;
    scope.entry(&path_to_raw(&target), EntryNeed::New)?; // permission of the new name
    dir.rename(&name, &dir, new_name, false)?;
    let _ = dir.sync();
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
    let empty = Plan { dest_dir: PathBuf::new(), tops: Vec::new(), need: EntryNeed::Change, items: Vec::new(), total_bytes: 0 };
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

/// Shift+F8 (unrestricted session).
pub fn delete_permanently(sources: &[PathBuf]) -> Report {
    delete_permanently_in(&HostScope, sources)
}

/// Shift+F8: removes files and directory trees permanently, through handles; symlinks are
/// removed, never followed. Confirmation is the caller's job.
pub fn delete_permanently_in(scope: &dyn Scope, sources: &[PathBuf]) -> Report {
    run_simple(sources, |src| {
        let (dir, name) = scope.entry(&path_to_raw(src), EntryNeed::Change)?;
        dir.remove_tree(&name)
    })
}

fn trash_unavailable(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::TrashUnavailable, msg)
}

/// Device of `path` or its nearest existing ancestor (metadata only: picks the XDG trash).
fn dev_of(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    // fs-audit: allow (metadata)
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

/// Why the trash failed; on a full disk with the way out (even the trash needs a little space).
fn trash_error(what: &str, e: &FcError) -> FcError {
    if journal::disk_full(e) {
        return trash_unavailable("the disk is full, there is no room even for the trash record; Shift+F8 deletes permanently");
    }
    trash_unavailable(format!("{what}: {}", e.message))
}

/// `name` inside `parent`, created private (`0o700`, never a chmod afterwards) when missing.
fn private_dir(parent: &DirHandle, name: &[u8]) -> Result<DirHandle, FcError> {
    let n = RawPath::from_bytes(name.to_vec());
    match parent.create_dir(&n, 0o700) {
        Ok(()) => {}
        Err(e) if e.code == ErrorCode::AlreadyExists => {}
        Err(e) => return Err(trash_error("cannot create the trash", &e)),
    }
    parent.open_dir_nofollow(&n).map_err(|e| trash_unavailable(format!("trash: {}", e.message)))
}

/// The trash for a source on device `dev` (XDG Trash spec), as handles to its `files` and
/// `info` and its path: the home trash on its own filesystem, else `$topdir/.Trash/$uid`
/// (sticky, not a symlink) or `$topdir/.Trash-$uid`; never across devices. A restricted
/// session has only the home trash (inside its writable area, decision 2).
struct Trash {
    path: PathBuf,
    top: Option<PathBuf>,
    files: DirHandle,
    info: DirHandle,
}

fn trash_for(scope: &dyn Scope, dev: u64, src: &Path, home_trash: &Path) -> Result<Trash, FcError> {
    let open = |path: &Path, top: Option<PathBuf>, base: DirHandle| -> Result<Trash, FcError> {
        Ok(Trash { path: path.to_path_buf(), top, files: private_dir(&base, b"files")?, info: private_dir(&base, b"info")? })
    };
    if dev_of(home_trash) == Some(dev) {
        let parent = home_trash.parent().ok_or_else(|| trash_unavailable("no trash directory"))?;
        let data = scope.dir(&path_to_raw(parent), Need::Create).map_err(|e| trash_unavailable(format!("trash: {}", e.message)))?;
        let name = home_trash.file_name().map(|n| n.as_bytes().to_vec()).unwrap_or_else(|| b"Trash".to_vec());
        return open(home_trash, None, private_dir(&data, &name)?);
    }
    if scope.restricted() {
        return Err(trash_unavailable(
            "the trash is not available in this session (it lies outside the writable area); Shift+F8 deletes permanently",
        ));
    }
    let top = topdir(src, dev);
    let uid = filecraft_platform::current_uid();
    let top_h = scope.dir(&path_to_raw(&top), Need::Write).map_err(|e| trash_unavailable(e.message))?;
    let shared = RawPath::from_bytes(b".Trash".to_vec());
    if let Ok(e) = top_h.entry(&shared)
        && e.kind == EntryKind::Dir
        && known(&e.mode).is_some_and(|m| m & 0o1000 != 0)
        && let Ok(sh) = top_h.open_dir_nofollow(&shared)
        && let Ok(t) = private_dir(&sh, uid.to_string().as_bytes())
        && let Ok(tr) = open(&top.join(".Trash").join(uid.to_string()), Some(top.clone()), t)
    {
        return Ok(tr);
    }
    let name = format!(".Trash-{uid}");
    let t = private_dir(&top_h, name.as_bytes())?;
    open(&top.join(name), Some(top.clone()), t)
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

/// In place of the home trash's directory: the system's own trash.
pub const SYSTEM_TRASH: &str = "";

/// F8 with the trash of the system itself ([`filecraft_platform::system_trash`], macOS): it does the
/// whole move and keeps its own record. It takes paths, so a restricted session does not get it.
fn system_trash_in(scope: &dyn Scope, sources: &[PathBuf]) -> Report {
    run_simple(sources, |src| {
        if scope.restricted() {
            return Err(trash_unavailable("the trash is not available in this session; Shift+F8 deletes permanently"));
        }
        let (dir, name) = scope.entry(&path_to_raw(src), EntryNeed::Change)?;
        dir.stamp(&name)?.ok_or_else(|| trash_unavailable("source vanished"))?;
        // fs-audit: allow (the system's trash takes a path; its directory without links, the name as it is)
        let parent = std::fs::canonicalize(src.parent().unwrap_or(Path::new("."))).map_err(|e| io_error(&e, "trash"))?;
        filecraft_platform::system_trash(&parent.join(raw_to_path(&name)))
    })
}

/// F8 (unrestricted session).
pub fn trash(sources: &[PathBuf], home_trash: &Path, journal_dir: Option<&Path>) -> Report {
    trash_in(&HostScope, sources, home_trash, journal_dir)
}

/// F8: moves each source into the trash. Reserves the name by creating `info/<name>.trashinfo`
/// exclusively, then renames (handle to handle) without replacing; an unavailable trash is an
/// error, never a silent permanent delete (FC-FS-06).
pub fn trash_in(scope: &dyn Scope, sources: &[PathBuf], home_trash: &Path, journal_dir: Option<&Path>) -> Report {
    if home_trash == Path::new(SYSTEM_TRASH) {
        return system_trash_in(scope, sources);
    }
    let mut journal = match journal_dir.filter(|d| journal::has_room(d, 0)).map(|d| Journal::begin(d, "trash")).transpose() {
        Ok(j) => j,
        Err(e) if journal::disk_full(&e) => None, // a crash could only leave an orphan `.trashinfo`
        Err(e) => return run_simple(sources, |_| Err(journal_error(e.clone()))),
    };
    let report = run_simple(sources, |src| {
        let (dir, name) = scope.entry(&path_to_raw(src), EntryNeed::Change)?;
        let dev = dir.stamp(&name)?.ok_or_else(|| trash_unavailable("source vanished"))?.dev;
        let trash = trash_for(scope, dev, src, home_trash)?;
        let (stem, ext) = split_stem(name.as_bytes());
        // fs-audit: allow (.trashinfo text)
        let abs = std::fs::canonicalize(src.parent().unwrap_or(Path::new("."))).map_err(|e| io_error(&e, "trash"))?.join(raw_to_path(&name));
        let shown = match &trash.top {
            Some(t) => abs.strip_prefix(t).map(Path::to_path_buf).unwrap_or(abs.clone()),
            None => abs.clone(),
        };
        let body = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent_encode(path_to_raw(&shown).as_bytes()), deletion_date());
        for n in 1u32..10_000 {
            let candidate = if n == 1 { name.clone() } else { with_middle(stem, &format!(".{n}"), ext) };
            let info_name = RawPath::from_bytes([candidate.as_bytes(), b".trashinfo"].concat());
            let info = trash.path.join("info").join(raw_to_path(&info_name));
            let file = trash.path.join("files").join(raw_to_path(&candidate));
            if let Some(j) = &mut journal {
                j.trash(src, &info, &file).map_err(journal_error)?;
            }
            match trash.info.create_file(&info_name, 0o600) {
                Ok(mut f) => {
                    if let Err(e) = f.write_all(body.as_bytes()).and_then(|()| f.sync_all()) {
                        let _ = trash.info.unlink(&info_name);
                        return Err(trash_error("cannot write the trash record", &io_error(&e, "trashinfo")));
                    }
                    fault("trash.info_written");
                    return match dir.rename(&name, &trash.files, &candidate, false) {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            let _ = trash.info.unlink(&info_name);
                            Err(if e.code == ErrorCode::CrossDevice { trash_unavailable("the trash is on another filesystem") } else { e })
                        }
                    };
                }
                Err(e) if e.code == ErrorCode::AlreadyExists => continue,
                Err(e) => {
                    return Err(trash_error("cannot reserve a name in the trash", &e).at_local(path_to_raw(&info).as_bytes()));
                }
            }
        }
        Err(trash_unavailable("no free name in the trash"))
    });
    if let Some(j) = journal {
        j.finish();
    }
    report
}
