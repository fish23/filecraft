//! Writing archives: pack (Alt+F5, FC-PACK-01) and changing a local ZIP (D-27).
//!
//! Both write a new file next to the target (`.<name>.filecraft-…`), fsync it and only then
//! publish it: pack without ever replacing an existing file, a ZIP change by an atomic rename
//! over the original after checking that the original did not change meanwhile. The original
//! stays intact until that rename; a crash leaves at most the hidden staging file.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use filecraft_model::{ErrorCode, FcError};

use super::tar;
use crate::ExtractCtl;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PackFormat {
    Zip,
    TarGz,
}

impl PackFormat {
    pub fn parse(s: &str) -> Option<PackFormat> {
        match s {
            "zip" => Some(PackFormat::Zip),
            "tar.gz" | "tgz" => Some(PackFormat::TarGz),
            _ => None,
        }
    }

    /// By the extension of the archive name.
    pub fn for_name(name: &[u8]) -> Option<PackFormat> {
        match super::archive_format(name)? {
            super::ArchiveFormat::Zip => Some(PackFormat::Zip),
            super::ArchiveFormat::TarGz => Some(PackFormat::TarGz),
            super::ArchiveFormat::Tar => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct WriteReport {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub failed: Vec<(PathBuf, FcError)>,
    pub cancelled: bool,
}

/// What to do when an added name already exists in the ZIP.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Overwrite,
    Skip,
    Cancel,
}

fn io(e: &io::Error, what: &str) -> FcError {
    filecraft_platform::io_error(e, what)
}

fn zip_err(e: &zip::result::ZipError, what: &str) -> FcError {
    match e {
        zip::result::ZipError::Io(i) => io(i, what),
        other => FcError::new(ErrorCode::InvalidParams, format!("{what}: {other}")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NodeKind {
    Dir,
    File,
    Symlink,
}

/// One local item to put into an archive, under `name` (archive path, no leading slash).
struct Node {
    fs: PathBuf,
    name: Vec<u8>,
    kind: NodeKind,
    size: u64,
    mtime: i64,
    mode: u32,
}

/// Walks the sources without following symlinks. Special files are reported, not packed.
fn collect(sources: &[PathBuf], prefix: &[u8], failed: &mut Vec<(PathBuf, FcError)>) -> Result<Vec<Node>, FcError> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for s in sources.iter().rev() {
        let base = s.file_name().ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "a source has no name"))?;
        let mut name = prefix.to_vec();
        if !name.is_empty() {
            name.push(b'/');
        }
        name.extend_from_slice(base.as_bytes());
        stack.push((s.clone(), name));
    }
    while let Some((fs, name)) = stack.pop() {
        let m = match std::fs::symlink_metadata(&fs) {
            Ok(m) => m,
            Err(e) => {
                failed.push((fs, io(&e, "stat")));
                continue;
            }
        };
        let ft = m.file_type();
        let kind = if ft.is_dir() {
            NodeKind::Dir
        } else if ft.is_file() {
            NodeKind::File
        } else if ft.is_symlink() {
            NodeKind::Symlink
        } else {
            failed.push((fs, FcError::new(ErrorCode::InvalidParams, "special files are not packed")));
            continue;
        };
        if kind == NodeKind::Dir {
            let mut children: Vec<_> =
                std::fs::read_dir(&fs).map_err(|e| io(&e, "read directory"))?.filter_map(Result::ok).map(|d| d.file_name()).collect();
            children.sort();
            for c in children.into_iter().rev() {
                let mut n = name.clone();
                n.push(b'/');
                n.extend_from_slice(c.as_bytes());
                stack.push((fs.join(&c), n));
            }
        }
        out.push(Node { size: if kind == NodeKind::File { m.len() } else { 0 }, mtime: m.mtime(), mode: m.mode() & 0o7777, fs, name, kind });
    }
    Ok(out)
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A new hidden staging file next to `target`.
fn staging_for(target: &Path, tag: &str) -> Result<(PathBuf, File), FcError> {
    let dir = target.parent().ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "no parent directory"))?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let path = dir.join(format!(".{name}.filecraft-{tag}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o644).open(&path).map_err(|e| io(&e, "create staging file"))?;
    Ok((path, f))
}

fn sync_dir(path: &Path) {
    if let Some(dir) = path.parent()
        && let Ok(d) = File::open(dir)
    {
        let _ = d.sync_all();
    }
}

fn zip_time(secs: i64) -> zip::DateTime {
    static ZONE: std::sync::OnceLock<filecraft_platform::TimeZone> = std::sync::OnceLock::new();
    let (y, m, d, h, mi, s) = ZONE.get_or_init(filecraft_platform::local_time_zone).local(secs);
    let small = |v: u32| u8::try_from(v).unwrap_or(0);
    u16::try_from(y)
        .ok()
        .and_then(|y| zip::DateTime::from_date_and_time(y, small(m), small(d), small(h), small(mi), small(s)).ok())
        .unwrap_or_default()
}

fn zip_options(n: &Node) -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip_time(n.mtime))
        .unix_permissions(n.mode)
        .large_file(n.size >= u64::from(u32::MAX) / 2)
}

/// Copies a local file into `out` in chunks, honouring cancellation; `false` when cancelled.
fn stream(src: &Path, expect: u64, out: &mut dyn Write, ctl: &mut dyn ExtractCtl, done: &mut u64) -> Result<bool, FcError> {
    let (mut f, _) = filecraft_platform::open_file_nofollow(src)?;
    let mut buf = vec![0u8; 256 << 10];
    let mut n_total = 0u64;
    loop {
        if ctl.cancelled() {
            return Ok(false);
        }
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io(&e, "read source")),
        };
        out.write_all(&buf[..n]).map_err(|e| io(&e, "write archive"))?;
        n_total += n as u64;
        *done += n as u64;
        ctl.progress(*done);
    }
    if n_total != expect {
        return Err(FcError::new(ErrorCode::StaleGeneration, format!("{} changed size while packing", src.display())));
    }
    Ok(true)
}

fn utf8_name(n: &Node) -> Result<&str, FcError> {
    std::str::from_utf8(&n.name).map_err(|_| FcError::new(ErrorCode::InvalidParams, "ZIP entry names must be UTF-8"))
}

/// Adds nodes to a ZIP writer; returns `false` when cancelled.
fn zip_add(w: &mut zip::ZipWriter<File>, nodes: &[Node], report: &mut WriteReport, ctl: &mut dyn ExtractCtl) -> Result<bool, FcError> {
    let mut done = 0u64;
    for n in nodes {
        let name = match utf8_name(n) {
            Ok(s) => s,
            Err(e) => {
                report.failed.push((n.fs.clone(), e));
                continue;
            }
        };
        let r = match n.kind {
            NodeKind::Dir => w.add_directory(name, zip_options(n)).map_err(|e| zip_err(&e, "write ZIP")),
            NodeKind::Symlink => match std::fs::read_link(&n.fs) {
                Ok(t) => w.add_symlink(name, t.to_string_lossy(), zip_options(n)).map_err(|e| zip_err(&e, "write ZIP")),
                Err(e) => Err(io(&e, "read symlink")),
            },
            NodeKind::File => {
                w.start_file(name, zip_options(n)).map_err(|e| zip_err(&e, "write ZIP"))?;
                if !stream(&n.fs, n.size, w, ctl, &mut done)? {
                    return Ok(false);
                }
                report.files += 1;
                report.bytes += n.size;
                Ok(())
            }
        };
        if let Err(e) = r {
            // A failed directory or link does not damage the archive; a failed file may have
            // left a partial entry, so it stops the whole write.
            if n.kind == NodeKind::File {
                return Err(e);
            }
            report.failed.push((n.fs.clone(), e));
        }
    }
    Ok(true)
}

/// Packs `sources` into a new archive `out` (never replacing an existing file).
pub fn pack(sources: &[PathBuf], out: &Path, format: PackFormat, ctl: &mut dyn ExtractCtl) -> Result<WriteReport, FcError> {
    if out.exists() || std::fs::symlink_metadata(out).is_ok() {
        return Err(FcError::new(ErrorCode::AlreadyExists, format!("{} already exists", out.display())));
    }
    let mut report = WriteReport::default();
    // Walk first: the staging file created below must not end up inside the archive.
    let nodes = collect(sources, b"", &mut report.failed)?;
    let needed: u64 = nodes.iter().map(|n| n.size).sum();
    let free = filecraft_platform::free_bytes(out.parent().unwrap_or(Path::new("/")))?;
    if needed > free {
        return Err(FcError::new(ErrorCode::InsufficientSpace, format!("packing may need up to {needed} bytes, {free} free")));
    }
    let (staging, file) = staging_for(out, "pack")?;
    let result = (|| -> Result<Option<File>, FcError> {
        match format {
            PackFormat::Zip => {
                let mut w = zip::ZipWriter::new(file);
                if !zip_add(&mut w, &nodes, &mut report, ctl)? {
                    return Ok(None);
                }
                Ok(Some(w.finish().map_err(|e| zip_err(&e, "finish ZIP"))?))
            }
            PackFormat::TarGz => {
                let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
                let mut w = tar::Writer::new(gz);
                let mut done = 0u64;
                for n in &nodes {
                    let mtime = u64::try_from(n.mtime).unwrap_or(0);
                    match n.kind {
                        NodeKind::Dir => w.dir(&n.name, mtime, n.mode).map_err(|e| io(&e, "write archive"))?,
                        NodeKind::Symlink => match std::fs::read_link(&n.fs) {
                            Ok(t) => w.symlink(&n.name, t.as_os_str().as_bytes(), mtime).map_err(|e| io(&e, "write archive"))?,
                            Err(e) => report.failed.push((n.fs.clone(), io(&e, "read symlink"))),
                        },
                        NodeKind::File => {
                            let (mut f, _) = filecraft_platform::open_file_nofollow(&n.fs)?;
                            let mut guarded = Guard { inner: &mut f, ctl: &mut *ctl, done: &mut done, cancelled: false };
                            let r = w.file(&n.name, n.size, mtime, n.mode, &mut guarded);
                            if guarded.cancelled {
                                return Ok(None);
                            }
                            r.map_err(|e| io(&e, "write archive"))?;
                            report.files += 1;
                            report.bytes += n.size;
                        }
                    }
                }
                let gz = w.finish().map_err(|e| io(&e, "write archive"))?;
                Ok(Some(gz.finish().map_err(|e| io(&e, "finish gzip"))?))
            }
        }
    })();
    let file = match result {
        Ok(Some(f)) => f,
        Ok(None) => {
            let _ = std::fs::remove_file(&staging);
            report.cancelled = true;
            return Ok(report);
        }
        Err(e) => {
            let _ = std::fs::remove_file(&staging);
            return Err(e);
        }
    };
    if let Err(e) = file.sync_all() {
        let _ = std::fs::remove_file(&staging);
        return Err(io(&e, "fsync archive"));
    }
    if let Err(e) = filecraft_platform::rename_noreplace(&staging, out) {
        let _ = std::fs::remove_file(&staging);
        return Err(e);
    }
    sync_dir(out);
    Ok(report)
}

/// A reader that stops (reports end of data) when the operation is cancelled.
struct Guard<'a> {
    inner: &'a mut File,
    ctl: &'a mut dyn ExtractCtl,
    done: &'a mut u64,
    cancelled: bool,
}

impl Read for Guard<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.ctl.cancelled() {
            self.cancelled = true;
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        *self.done += n as u64;
        self.ctl.progress(*self.done);
        Ok(n)
    }
}

/// A change to a local ZIP (D-27). Paths are inside the archive, without a leading slash
/// (`""` is the root).
pub enum ZipEdit {
    /// Local files and directories into directory `dest`.
    Add {
        dest: Vec<u8>,
        sources: Vec<PathBuf>,
    },
    Mkdir(Vec<u8>),
    /// Entries (files, or directories with everything below them).
    Delete(Vec<Vec<u8>>),
    Rename {
        from: Vec<u8>,
        to: Vec<u8>,
    },
}

fn under(name: &[u8], path: &[u8]) -> bool {
    name == path || (name.len() > path.len() && name.starts_with(path) && name[path.len()] == b'/')
}

/// Applies `edit` to the ZIP at `zip_path` by writing a new archive and replacing the old one.
pub fn zip_edit(
    zip_path: &Path,
    edit: &ZipEdit,
    max_entries: u64,
    ctl: &mut dyn ExtractCtl,
    on_collision: &mut dyn FnMut(&[u8]) -> Choice,
) -> Result<WriteReport, FcError> {
    let original = std::fs::symlink_metadata(zip_path).map_err(|e| io(&e, "stat ZIP"))?;
    if !original.is_file() {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a regular file"));
    }
    let stamp = (original.dev(), original.ino(), original.len(), original.mtime(), original.mtime_nsec());
    // Never a FIFO or device swapped in after the stat (review B1), and still the file examined.
    let (mut src, opened) = filecraft_platform::open_file_nofollow(zip_path)?;
    if (opened.dev, opened.ino) != (original.dev(), original.ino()) {
        return Err(FcError::new(ErrorCode::StaleGeneration, "the ZIP was replaced while it was opened; nothing changed"));
    }
    fc_zip::check_entry_count_seekable(&mut src, max_entries).map_err(|e| FcError::new(ErrorCode::LimitExceeded, e.to_string()))?;
    let mut old = zip::ZipArchive::new(src).map_err(|e| zip_err(&e, "read ZIP"))?;
    // Old entries by normalized name; `None` = dropped, `Some(name)` = kept under that name.
    let mut keep: Vec<Option<Vec<u8>>> = Vec::with_capacity(old.len());
    for i in 0..old.len() {
        let f = old.by_index_raw(i).map_err(|e| zip_err(&e, "read ZIP"))?;
        keep.push(f.enclosed_name().and_then(|p| super::normalize(p.as_os_str().as_bytes())));
    }
    let exists = |keep: &[Option<Vec<u8>>], path: &[u8]| keep.iter().flatten().any(|n| under(n, path));
    let mut report = WriteReport::default();
    let mut nodes = Vec::new();
    match edit {
        ZipEdit::Add { dest, sources } => {
            if !dest.is_empty() && !keep.iter().flatten().any(|n| under(n, dest)) {
                return Err(FcError::new(ErrorCode::NotFound, "no such directory in the archive"));
            }
            for n in collect(sources, dest, &mut report.failed)? {
                let taken = keep.iter().position(|k| k.as_deref() == Some(n.name.as_slice()));
                let dir_exists = n.kind == NodeKind::Dir && exists(&keep, &n.name);
                match (taken, n.kind) {
                    (_, NodeKind::Dir) if dir_exists => continue, // merge into the existing directory
                    (Some(i), _) => match on_collision(&n.name) {
                        Choice::Overwrite => keep[i] = None,
                        Choice::Skip => {
                            report.skipped += 1;
                            continue;
                        }
                        Choice::Cancel => {
                            report.cancelled = true;
                            return Ok(report);
                        }
                    },
                    (None, _) => {}
                }
                nodes.push(n);
            }
        }
        ZipEdit::Mkdir(path) => {
            if exists(&keep, path) {
                return Err(FcError::new(ErrorCode::AlreadyExists, "already exists in the archive"));
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
            nodes.push(Node { fs: PathBuf::new(), name: path.clone(), kind: NodeKind::Dir, size: 0, mtime: now, mode: 0o755 });
        }
        ZipEdit::Delete(paths) => {
            for p in paths {
                if !exists(&keep, p) {
                    report.failed.push((PathBuf::from(OsStr::from_bytes(p)), FcError::new(ErrorCode::NotFound, "no such entry in the archive")));
                }
                for k in &mut keep {
                    if k.as_deref().is_some_and(|n| under(n, p)) {
                        *k = None;
                        report.files += 1;
                    }
                }
            }
        }
        ZipEdit::Rename { from, to } => {
            if !exists(&keep, from) {
                return Err(FcError::new(ErrorCode::NotFound, "no such entry in the archive"));
            }
            if exists(&keep, to) {
                return Err(FcError::new(ErrorCode::AlreadyExists, "the new name exists in the archive"));
            }
            for k in keep.iter_mut().flatten() {
                if under(k, from) {
                    *k = [to.as_slice(), &k[from.len()..]].concat();
                }
            }
        }
    }
    let (staging, file) = staging_for(zip_path, "zip")?;
    let fail = |e: FcError| {
        let _ = std::fs::remove_file(&staging);
        Err(e)
    };
    let mut w = zip::ZipWriter::new(file);
    for (i, k) in keep.iter().enumerate() {
        let Some(name) = k else { continue };
        let Ok(name) = std::str::from_utf8(name) else {
            return fail(FcError::new(ErrorCode::InvalidParams, "ZIP entry names must be UTF-8"));
        };
        let f = match old.by_index_raw(i) {
            Ok(f) => f,
            Err(e) => return fail(zip_err(&e, "read ZIP")),
        };
        let is_dir = f.is_dir();
        let name = if is_dir && !name.ends_with('/') { format!("{name}/") } else { name.to_owned() };
        if let Err(e) = w.raw_copy_file_rename(f, name) {
            return fail(zip_err(&e, "copy ZIP entry"));
        }
    }
    match zip_add(&mut w, &nodes, &mut report, ctl) {
        Ok(true) => {}
        Ok(false) => {
            let _ = std::fs::remove_file(&staging);
            report.cancelled = true;
            return Ok(report);
        }
        Err(e) => return fail(e),
    }
    let file = match w.finish() {
        Ok(f) => f,
        Err(e) => return fail(zip_err(&e, "finish ZIP")),
    };
    if let Err(e) = file.sync_all() {
        return fail(io(&e, "fsync ZIP"));
    }
    // The new archive must read back before it replaces anything.
    let check = File::open(&staging).map_err(|e| io(&e, "reopen")).and_then(|f| zip::ZipArchive::new(f).map_err(|e| zip_err(&e, "verify ZIP")));
    if let Err(e) = check {
        return fail(e);
    }
    let now = std::fs::symlink_metadata(zip_path).map_err(|e| io(&e, "stat ZIP"));
    match now {
        Ok(m) if (m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()) == stamp => {}
        Ok(_) => return fail(FcError::new(ErrorCode::StaleGeneration, "the ZIP changed while it was being rewritten; nothing was replaced")),
        Err(e) => return fail(e),
    }
    let _ = std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(original.mode() & 0o7777));
    if let Err(e) = filecraft_platform::rename_replace(&staging, zip_path) {
        return fail(e);
    }
    sync_dir(zip_path);
    Ok(report)
}
