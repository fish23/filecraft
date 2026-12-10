//! Copying out of archives (F5 from an archive panel, FC-VFS-01, FC-MCP-03): the chosen entries
//! are extracted into a private staging directory next to the target (same filesystem), then
//! moved into place by the ordinary move with its collision rules (D-20) and journal. Whatever
//! stays in the staging directory (skipped, cancelled) is removed with it.

use std::path::{Path, PathBuf};

use filecraft_model::{ErrorCode, FcError, Location, OpState, ProgressEvent};
use filecraft_ops::{CopyOptions, OpUi, Report};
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
pub fn copy_out(
    vfs: &Vfs,
    sources: &[Location],
    dest: &Path,
    opts: &CopyOptions,
    ui: &mut dyn OpUi,
    into: Option<&std::ffi::OsStr>,
) -> Result<Report, FcError> {
    if !dest.is_dir() {
        return Err(FcError::new(ErrorCode::NotADirectory, "the target is not a directory"));
    }
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staging = dest.join(format!(".filecraft-extract-{}-{seq}", std::process::id()));
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&staging).map_err(|e| filecraft_platform::io_error(&e, "create staging directory"))?;
    }
    let result = match into {
        Some(name) => std::fs::create_dir(staging.join(name))
            .map_err(|e| filecraft_platform::io_error(&e, "create directory"))
            .and_then(|()| run(vfs, sources, &staging, &staging.join(name), dest, opts, ui)),
        None => run(vfs, sources, &staging, &staging, dest, opts, ui),
    };
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Extracts into `target` (inside `staging`), then moves what `staging` holds into `dest`.
fn run(
    vfs: &Vfs,
    sources: &[Location],
    staging: &Path,
    target: &Path,
    dest: &Path,
    opts: &CopyOptions,
    ui: &mut dyn OpUi,
) -> Result<Report, FcError> {
    let mut failed: Vec<(PathBuf, FcError)> = Vec::new();
    let mut ctl = Ctl { ui, before: 0, last: 0 };
    for src in sources {
        match vfs.extract(src, target, &mut ctl) {
            Ok(r) => {
                failed.extend(r.failed.into_iter().map(|(p, e)| (PathBuf::from(format!("{}::/{}", container_display(src), p.display_lossy())), e)));
                if r.cancelled {
                    return Ok(Report { state: OpState::Cancelled, copied: 0, skipped: 0, failed });
                }
            }
            Err(e) => failed.push((PathBuf::from(src.display()), e)),
        }
        ctl.before += ctl.last;
        ctl.last = 0;
    }
    let ui = ctl.ui;
    if ui.cancelled() {
        return Ok(Report { state: OpState::Cancelled, copied: 0, skipped: 0, failed });
    }
    if opts.no_symlinks {
        drop_symlinks(staging, &mut failed);
    }
    let mut items: Vec<PathBuf> =
        std::fs::read_dir(staging).map_err(|e| filecraft_platform::io_error(&e, "read staging"))?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    items.sort();
    if items.is_empty() {
        let state = if failed.is_empty() { OpState::Completed } else { OpState::Failed };
        return Ok(Report { state, copied: 0, skipped: 0, failed });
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
fn drop_symlinks(dir: &Path, failed: &mut Vec<(PathBuf, FcError)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_symlink() => {
                let _ = std::fs::remove_file(&path);
                let name = path.file_name().map(PathBuf::from).unwrap_or_default();
                failed.push((name, FcError::new(ErrorCode::PolicyDenied, "symbolic links are not created in a restricted session")));
            }
            Ok(t) if t.is_dir() => drop_symlinks(&path, failed),
            _ => {}
        }
    }
}

fn container_display(loc: &Location) -> String {
    match loc {
        Location::Archive { container, .. } => container.display(),
        other => other.display(),
    }
}
