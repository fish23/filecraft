//! Copying out of archives (F5 from an archive panel, FC-VFS-01, FC-MCP-03): the chosen entries
//! are extracted into a private staging directory next to the target (same filesystem), then
//! moved into place by the ordinary move with its collision rules (D-20) and journal. Whatever
//! stays in the staging directory (skipped, cancelled) is removed with it.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_model::{EntryKind, ErrorCode, FcError, Location, OpState, ProgressEvent, RawPath};
use filecraft_ops::{CopyOptions, OpUi, Report};
use filecraft_platform::DirHandle;
use filecraft_vfs::{ExtractCtl, Vfs};

struct Ctl<'a> {
    ui: &'a mut dyn OpUi,
    before: u64,
    last: u64,
}

impl ExtractCtl for Ctl<'_> {
    fn cancelled(&self) -> bool {
        self.ui.cancelled()
    }

    fn progress(&mut self, bytes: u64) {
        self.last = bytes;
        let ev = ProgressEvent { operation_id: 0, done_bytes: self.before + bytes, total_bytes: None, done_items: 0, total_items: None };
        self.ui.progress(&ev);
    }
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Extracts `sources` (archive locations) and moves the results into `dest`.
/// With `into`, everything lands in a new directory of that name (unpack into a subdirectory).
/// The destination is opened through `opts.scope` now, and the private staging directory is
/// created, filled and removed through handles (review P1).
pub fn copy_out(
    vfs: &Vfs,
    sources: &[Location],
    dest: &Path,
    opts: &CopyOptions,
    ui: &mut dyn OpUi,
    into: Option<&std::ffi::OsStr>,
) -> Result<Report, FcError> {
    let dir = opts
        .scope
        .dir(&filecraft_platform::path_to_raw(dest), filecraft_platform::Need::Write)
        .map_err(|e| if e.code == ErrorCode::NotADirectory { FcError::new(ErrorCode::NotADirectory, "the target is not a directory") } else { e })?;
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staging_name = RawPath::from_bytes(format!(".filecraft-extract-{}-{seq}", std::process::id()).into_bytes());
    dir.create_dir(&staging_name, 0o700)?;
    let staging = dest.join(filecraft_platform::raw_to_path(&staging_name));
    let result = (|| {
        let staged = Arc::new(dir.open_dir_nofollow(&staging_name)?);
        match into {
            Some(name) => {
                let n = RawPath::from_bytes(name.as_bytes().to_vec());
                staged.create_dir(&n, 0o755)?;
                let target = Arc::new(staged.open_dir_nofollow(&n)?);
                run(vfs, sources, &staging, &staged, &target, dest, opts, ui)
            }
            None => run(vfs, sources, &staging, &staged, &staged, dest, opts, ui),
        }
    })();
    let _ = dir.remove_tree(&staging_name);
    result
}

/// Extracts into `target` (inside `staged`), then moves what `staged` holds into `dest`.
#[allow(clippy::too_many_arguments)]
fn run(
    vfs: &Vfs,
    sources: &[Location],
    staging: &Path,
    staged: &Arc<DirHandle>,
    target: &Arc<DirHandle>,
    dest: &Path,
    opts: &CopyOptions,
    ui: &mut dyn OpUi,
) -> Result<Report, FcError> {
    let mut failed: Vec<(PathBuf, FcError)> = Vec::new();
    // Git sources: all their missing blobs in one connection per mount (SPEC §17.4).
    if let Err(e) = vfs.git_prefetch_for_copy(sources) {
        failed.push((PathBuf::new(), e));
    }
    let mut ctl = Ctl { ui, before: 0, last: 0 };
    for src in sources {
        match vfs.extract_into(src, target, &mut ctl) {
            Ok(r) => {
                // The source is the archive file; the error names the entry as a location.
                let container = innermost_container(src);
                failed.extend(r.failed.into_iter().map(|(p, e)| {
                    let entry =
                        Location::Archive { container: Box::new(src_container(src)), entry: RawPath::from_bytes([b"/", p.as_bytes()].concat()) };
                    (container.clone(), e.with_subject(entry))
                }));
                if r.cancelled {
                    return Ok(Report { state: OpState::Cancelled, copied: 0, skipped: 0, failed, located: Vec::new() });
                }
            }
            Err(e) => failed.push((innermost_container(src), e.with_subject(src.clone()))),
        }
        ctl.before += ctl.last;
        ctl.last = 0;
    }
    let ui = ctl.ui;
    if ui.cancelled() {
        return Ok(Report { state: OpState::Cancelled, copied: 0, skipped: 0, failed, located: Vec::new() });
    }
    if opts.no_symlinks || opts.scope.restricted() {
        drop_symlinks(staged, Path::new(""), &mut failed);
    }
    let mut items: Vec<PathBuf> = staged.list()?.into_iter().map(|e| staging.join(filecraft_platform::raw_to_path(&e.name))).collect();
    items.sort();
    if items.is_empty() {
        let state = if failed.is_empty() { OpState::Completed } else { OpState::Failed };
        return Ok(Report { state, copied: 0, skipped: 0, failed, located: Vec::new() });
    }
    let mut report = filecraft_ops::run_move(&items, dest, opts, ui)?;
    if !failed.is_empty() {
        report.state = match report.state {
            OpState::Completed if report.copied > 0 => OpState::Partial,
            OpState::Completed => OpState::Failed,
            s => s,
        };
        report.failed.extend(failed);
    }
    Ok(report)
}

/// Restricted session: links extracted from an archive are removed from the staging area before
/// anything is moved into place, and reported (ADDON Access Policy: no new symlinks).
fn drop_symlinks(dir: &DirHandle, shown: &Path, failed: &mut Vec<(PathBuf, FcError)>) {
    let Ok(entries) = dir.list() else { return };
    for e in entries {
        let name = shown.join(filecraft_platform::raw_to_path(&e.name));
        match e.kind {
            EntryKind::Symlink => {
                let _ = dir.unlink(&e.name);
                failed.push((name, FcError::new(ErrorCode::PolicyDenied, "symbolic links are not created in a restricted session")));
            }
            EntryKind::Dir => {
                if let Ok(sub) = dir.open_dir_nofollow(&e.name) {
                    drop_symlinks(&sub, &name, failed);
                }
            }
            _ => {}
        }
    }
}

/// The archive an archive location is in (its container location).
fn src_container(loc: &Location) -> Location {
    match loc {
        Location::Archive { container, .. } => container.as_ref().clone(),
        other => other.clone(),
    }
}

/// The local file an archive location ultimately lives in (reported as the source).
fn innermost_container(loc: &Location) -> PathBuf {
    let mut cur = loc;
    while let Location::Archive { container, .. } = cur {
        cur = container;
    }
    match cur {
        Location::Local(p) => filecraft_platform::raw_to_path(p),
        _ => PathBuf::new(),
    }
}
