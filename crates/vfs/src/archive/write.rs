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
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use filecraft_model::{EntryKind, ErrorCode, FcError, Field, RawPath};
use filecraft_platform::{DirHandle, EntryNeed, HostScope, Scope};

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

/// One local item to put into an archive, under `name` (archive path, no leading slash). It is
/// read through its directory handle (review P1); `shown` is for reports only.
struct Node {
    at: Option<(Arc<DirHandle>, RawPath)>,
    shown: PathBuf,
    name: Vec<u8>,
    kind: NodeKind,
    size: u64,
    mtime: i64,
    mode: u32,
}

/// Walks the sources through `scope` and handles, without following symlinks. Special files are
/// reported, not packed.
fn collect(scope: &dyn Scope, sources: &[PathBuf], prefix: &[u8], failed: &mut Vec<(PathBuf, FcError)>) -> Result<Vec<Node>, FcError> {
    let mut out = Vec::new();
    let mut stack: Vec<(Arc<DirHandle>, RawPath, PathBuf, Vec<u8>)> = Vec::new();
    for s in sources.iter().rev() {
        let (dir, base) = scope.entry(&filecraft_platform::path_to_raw(s), EntryNeed::Read)?;
        let mut name = prefix.to_vec();
        if !name.is_empty() {
            name.push(b'/');
        }
        name.extend_from_slice(base.as_bytes());
        stack.push((Arc::new(dir), base, s.clone(), name));
    }
    while let Some((dir, base, shown, name)) = stack.pop() {
        let e = match dir.entry(&base) {
            Ok(e) => e,
            Err(e) => {
                failed.push((shown, e));
                continue;
            }
        };
        let kind = match e.kind {
            EntryKind::Dir => NodeKind::Dir,
            EntryKind::File => NodeKind::File,
            EntryKind::Symlink => NodeKind::Symlink,
            EntryKind::Other => {
                failed.push((shown, FcError::new(ErrorCode::InvalidParams, "special files are not packed")));
                continue;
            }
        };
        let known = |f: &Field<u64>| if let Field::Known(v) = f { *v } else { 0 };
        let size = if kind == NodeKind::File { known(&e.size) } else { 0 };
        let mtime = if let Field::Known(ns) = e.modified_ns { i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0) } else { 0 };
        let mode = if let Field::Known(m) = e.mode { m } else { 0o644 };
        if kind == NodeKind::Dir {
            let sub = Arc::new(dir.open_dir_nofollow(&base)?);
            let mut children = sub.list()?;
            children.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
            for c in children.into_iter().rev() {
                let mut n = name.clone();
                n.push(b'/');
                n.extend_from_slice(c.name.as_bytes());
                stack.push((sub.clone(), c.name.clone(), shown.join(filecraft_platform::raw_to_path(&c.name)), n));
            }
        }
        out.push(Node { at: Some((dir, base)), shown, name, kind, size, mtime, mode });
    }
    Ok(out)
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A new hidden staging file in `dir`, next to `name`.
fn staging_in(dir: &DirHandle, name: &RawPath, tag: &str) -> Result<(RawPath, File), FcError> {
    let shown = String::from_utf8_lossy(name.as_bytes()).into_owned();
    loop {
        let stage =
            RawPath::from_bytes(format!(".{shown}.filecraft-{tag}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)).into_bytes());
        match dir.create_file_rw(&stage, 0o644) {
            Ok(f) => return Ok((stage, f)),
            Err(e) if e.code == ErrorCode::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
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
fn stream(n: &Node, out: &mut dyn Write, ctl: &mut dyn ExtractCtl, done: &mut u64) -> Result<bool, FcError> {
    let mut f = open_node(n)?;
    let expect = n.size;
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
        return Err(FcError::new(ErrorCode::StaleGeneration, "the file changed size while packing")
            .at_local(filecraft_platform::path_to_raw(&n.shown).as_bytes()));
    }
    Ok(true)
}

fn open_node(n: &Node) -> Result<File, FcError> {
    let (dir, name) = n.at.as_ref().ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "nothing to read"))?;
    dir.open_file(name)
}

fn read_link_node(n: &Node) -> Result<RawPath, FcError> {
    let (dir, name) = n.at.as_ref().ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "nothing to read"))?;
    dir.read_link(name)
}

fn utf8_name(n: &Node) -> Result<&str, FcError> {
    std::str::from_utf8(&n.name).map_err(|_| FcError::new(ErrorCode::InvalidParams, "ZIP entry names must be UTF-8"))
}

/// What a ZIP is written into. `ZipWriter` finishes the archive even when it is dropped after an
/// error and complains on stderr when that fails, over the screen of the TUI. After the first
/// error this takes everything silently: the caller has the error, removes the file, and
/// [`Quiet::done`] never gives out one that failed.
struct Quiet<W> {
    inner: W,
    failed: bool,
}

impl<W> Quiet<W> {
    fn new(inner: W) -> Quiet<W> {
        Quiet { inner, failed: false }
    }

    fn note<T>(&mut self, r: io::Result<T>) -> io::Result<T> {
        self.failed |= r.as_ref().is_err_and(|e| e.kind() != io::ErrorKind::Interrupted);
        r
    }

    fn done(self) -> Result<W, FcError> {
        if self.failed { Err(FcError::new(ErrorCode::Io, "the archive was not written whole")) } else { Ok(self.inner) }
    }
}

impl<W: Write> Write for Quiet<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.failed {
            return Ok(buf.len());
        }
        let r = self.inner.write(buf);
        self.note(r)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.failed {
            return Ok(());
        }
        let r = self.inner.flush();
        self.note(r)
    }
}

impl<W: io::Seek> io::Seek for Quiet<W> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        let r = self.inner.seek(pos);
        if self.failed { r.or(Ok(0)) } else { self.note(r) }
    }
}

/// Adds nodes to a ZIP writer; returns `false` when cancelled.
fn zip_add(w: &mut zip::ZipWriter<Quiet<File>>, nodes: &[Node], report: &mut WriteReport, ctl: &mut dyn ExtractCtl) -> Result<bool, FcError> {
    let mut done = 0u64;
    for n in nodes {
        let name = match utf8_name(n) {
            Ok(s) => s,
            Err(e) => {
                report.failed.push((n.shown.clone(), e));
                continue;
            }
        };
        let r = match n.kind {
            NodeKind::Dir => w.add_directory(name, zip_options(n)).map_err(|e| zip_err(&e, "write ZIP")),
            NodeKind::Symlink => match read_link_node(n) {
                Ok(t) => w.add_symlink(name, t.display_lossy(), zip_options(n)).map_err(|e| zip_err(&e, "write ZIP")),
                Err(e) => Err(e),
            },
            NodeKind::File => {
                w.start_file(name, zip_options(n)).map_err(|e| zip_err(&e, "write ZIP"))?;
                if !stream(n, w, ctl, &mut done)? {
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
            report.failed.push((n.shown.clone(), e));
        }
    }
    Ok(true)
}

/// Packs `sources` into a new archive `out` (unrestricted session).
pub fn pack(sources: &[PathBuf], out: &Path, format: PackFormat, ctl: &mut dyn ExtractCtl) -> Result<WriteReport, FcError> {
    pack_in(&HostScope, sources, out, format, ctl)
}

/// Packs `sources` into a new archive `out` (never replacing an existing file), through `scope`:
/// the sources are read and the archive is staged and published through directory handles
/// opened now (review P1).
pub fn pack_in(scope: &dyn Scope, sources: &[PathBuf], out: &Path, format: PackFormat, ctl: &mut dyn ExtractCtl) -> Result<WriteReport, FcError> {
    let (dir, out_name) = scope.entry(&filecraft_platform::path_to_raw(out), EntryNeed::New)?;
    if dir.exists(&out_name) {
        return Err(FcError::new(ErrorCode::AlreadyExists, "the archive already exists").at_local(filecraft_platform::path_to_raw(out).as_bytes()));
    }
    let mut report = WriteReport::default();
    // Walk first: the staging file created below must not end up inside the archive.
    let nodes = collect(scope, sources, b"", &mut report.failed)?;
    let needed: u64 = nodes.iter().map(|n| n.size).sum();
    let free = dir.free_bytes()?;
    if needed > free {
        return Err(FcError::new(ErrorCode::InsufficientSpace, format!("packing may need up to {needed} bytes, {free} free")));
    }
    let (staging, file) = staging_in(&dir, &out_name, "pack")?;
    let result = (|| -> Result<Option<File>, FcError> {
        match format {
            PackFormat::Zip => {
                let mut w = zip::ZipWriter::new(Quiet::new(file));
                if !zip_add(&mut w, &nodes, &mut report, ctl)? {
                    return Ok(None);
                }
                Ok(Some(w.finish().map_err(|e| zip_err(&e, "finish ZIP"))?.done()?))
            }
            PackFormat::TarGz => {
                let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
                let mut w = tar::Writer::new(gz);
                let mut done = 0u64;
                for n in &nodes {
                    let mtime = u64::try_from(n.mtime).unwrap_or(0);
                    match n.kind {
                        NodeKind::Dir => w.dir(&n.name, mtime, n.mode).map_err(|e| io(&e, "write archive"))?,
                        NodeKind::Symlink => match read_link_node(n) {
                            Ok(t) => w.symlink(&n.name, t.as_bytes(), mtime).map_err(|e| io(&e, "write archive"))?,
                            Err(e) => report.failed.push((n.shown.clone(), e)),
                        },
                        NodeKind::File => {
                            let mut f = open_node(n)?;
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
    let remove = || {
        let _ = dir.unlink(&staging);
    };
    let file = match result {
        Ok(Some(f)) => f,
        Ok(None) => {
            remove();
            report.cancelled = true;
            return Ok(report);
        }
        Err(e) => {
            remove();
            return Err(e);
        }
    };
    if let Err(e) = file.sync_all() {
        remove();
        return Err(io(&e, "fsync archive"));
    }
    if let Err(e) = dir.publish_new(&staging, &out_name) {
        remove();
        return Err(e);
    }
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

/// Applies `edit` to the ZIP at `zip_path` (unrestricted session).
pub fn zip_edit(
    zip_path: &Path,
    edit: &ZipEdit,
    max_entries: u64,
    ctl: &mut dyn ExtractCtl,
    on_collision: &mut dyn FnMut(&[u8]) -> Choice,
) -> Result<WriteReport, FcError> {
    zip_edit_in(&HostScope, zip_path, edit, max_entries, ctl, on_collision)
}

/// Applies `edit` to the ZIP at `zip_path` by writing a new archive beside it and replacing the
/// old one, all through the directory handle opened through `scope` now (review P1).
pub fn zip_edit_in(
    scope: &dyn Scope,
    zip_path: &Path,
    edit: &ZipEdit,
    max_entries: u64,
    ctl: &mut dyn ExtractCtl,
    on_collision: &mut dyn FnMut(&[u8]) -> Choice,
) -> Result<WriteReport, FcError> {
    let (dir, zip_name) = scope.entry(&filecraft_platform::path_to_raw(zip_path), EntryNeed::Change)?;
    // Never a FIFO or device, never through a symlink (review B1).
    let (mut src, original) = dir.open_file_stamped(&zip_name)?;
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
            for n in collect(scope, sources, dest, &mut report.failed)? {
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
            nodes.push(Node { at: None, shown: PathBuf::new(), name: path.clone(), kind: NodeKind::Dir, size: 0, mtime: now, mode: 0o755 });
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
    let (staging, file) = staging_in(&dir, &zip_name, "zip")?;
    let fail = |e: FcError| {
        let _ = dir.unlink(&staging);
        Err(e)
    };
    let mut w = zip::ZipWriter::new(Quiet::new(file));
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
            let _ = dir.unlink(&staging);
            report.cancelled = true;
            return Ok(report);
        }
        Err(e) => return fail(e),
    }
    let file = match w.finish().map_err(|e| zip_err(&e, "finish ZIP")).and_then(Quiet::done) {
        Ok(f) => f,
        Err(e) => return fail(e),
    };
    if let Err(e) = file.sync_all() {
        return fail(io(&e, "fsync ZIP"));
    }
    // The new archive must read back before it replaces anything.
    let check = dir.open_file(&staging).and_then(|f| zip::ZipArchive::new(f).map_err(|e| zip_err(&e, "verify ZIP")));
    if let Err(e) = check {
        return fail(e);
    }
    match dir.stamp(&zip_name) {
        Ok(Some(now)) if (now.dev, now.ino, now.size, now.mtime_ns) == (original.dev, original.ino, original.size, original.mtime_ns) => {}
        Ok(_) => return fail(FcError::new(ErrorCode::StaleGeneration, "the ZIP changed while it was being rewritten; nothing was replaced")),
        Err(e) => return fail(e),
    }
    let _ = file.set_permissions(std::fs::Permissions::from_mode(original.mode & 0o7777));
    if let Err(e) = dir.rename(&staging, &dir, &zip_name, true) {
        return fail(e);
    }
    let _ = dir.sync();
    Ok(report)
}

/// One item to pack read through the VFS (a sandbox, FC.08): its location and archive name.
struct VfsNode {
    at: filecraft_model::Location,
    name: Vec<u8>,
    kind: NodeKind,
    size: u64,
    mtime: i64,
    mode: u32,
}

fn vfs_nodes(
    vfs: &crate::Vfs,
    sources: &[filecraft_model::Location],
    failed: &mut Vec<(filecraft_model::Location, FcError)>,
) -> Result<Vec<VfsNode>, FcError> {
    let mut out = Vec::new();
    let mut stack: Vec<(filecraft_model::Location, Vec<u8>)> = Vec::new();
    for s in sources.iter().rev() {
        let e = vfs.stat(s)?;
        stack.push((s.clone(), e.name.as_bytes().to_vec()));
    }
    while let Some((at, name)) = stack.pop() {
        let e = match vfs.stat(&at) {
            Ok(e) => e,
            Err(e) => {
                failed.push((at, e));
                continue;
            }
        };
        let kind = match e.kind {
            EntryKind::Dir => NodeKind::Dir,
            EntryKind::File => NodeKind::File,
            EntryKind::Symlink | EntryKind::Other => {
                failed.push((at, FcError::new(ErrorCode::Unsupported, "symbolic links and special files are not packed here")));
                continue;
            }
        };
        let known = |f: &Field<u64>| if let Field::Known(v) = f { *v } else { 0 };
        let size = if kind == NodeKind::File { known(&e.size) } else { 0 };
        let mtime = if let Field::Known(ns) = e.modified_ns { i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0) } else { 0 };
        let mode = if let Field::Known(m) = e.mode { m } else { 0o644 };
        if kind == NodeKind::Dir {
            let mut children = vfs.list(&at)?;
            children.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
            for c in children.into_iter().rev() {
                let mut n = name.clone();
                n.push(b'/');
                n.extend_from_slice(c.name.as_bytes());
                stack.push((vfs.child(&at, &c.name)?, n));
            }
        }
        out.push(VfsNode { at, name, kind, size, mtime, mode });
    }
    Ok(out)
}

/// Copies one file read through the VFS into `out`, honouring cancellation; `false` when
/// cancelled.
fn vfs_stream(vfs: &crate::Vfs, n: &VfsNode, out: &mut dyn Write, ctl: &mut dyn ExtractCtl, done: &mut u64) -> Result<bool, FcError> {
    let mut cancelled = false;
    let mut total = 0u64;
    vfs.with_reader(&n.at, u64::MAX, &mut |r| {
        let mut buf = vec![0u8; 256 << 10];
        loop {
            if ctl.cancelled() {
                cancelled = true;
                return Ok(());
            }
            let k = match r.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io(&e, "read source")),
            };
            out.write_all(&buf[..k]).map_err(|e| io(&e, "write archive"))?;
            total += k as u64;
            *done += k as u64;
            ctl.progress(*done);
        }
    })?;
    if !cancelled && total != n.size {
        return Err(FcError::new(ErrorCode::StaleGeneration, "the file changed size while packing"));
    }
    Ok(!cancelled)
}

/// What [`pack_locations`] returns: the report, failures by location, and the finished writer
/// (`None` when cancelled).
pub type PackOutcome<W> = (WriteReport, Vec<(filecraft_model::Location, FcError)>, Option<W>);

/// Packs `sources`, read through the VFS, into `out` (FC.08: a sandbox packs into its own
/// overlay through a streamed write). Returns the report and the finished writer (`None` when
/// cancelled). Failures are reported by location.
pub fn pack_locations<W: Write + io::Seek>(
    vfs: &crate::Vfs,
    sources: &[filecraft_model::Location],
    out: W,
    format: PackFormat,
    ctl: &mut dyn ExtractCtl,
) -> Result<PackOutcome<W>, FcError> {
    let mut report = WriteReport::default();
    let mut failed = Vec::new();
    let nodes = vfs_nodes(vfs, sources, &mut failed)?;
    let mut done = 0u64;
    let utf8 = |n: &VfsNode| {
        std::str::from_utf8(&n.name).map(str::to_owned).map_err(|_| FcError::new(ErrorCode::InvalidParams, "ZIP entry names must be UTF-8"))
    };
    let finished = match format {
        PackFormat::Zip => {
            let mut w = zip::ZipWriter::new(Quiet::new(out));
            for n in &nodes {
                let name = match utf8(n) {
                    Ok(s) => s,
                    Err(e) => {
                        failed.push((n.at.clone(), e));
                        continue;
                    }
                };
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .last_modified_time(zip_time(n.mtime))
                    .unix_permissions(n.mode)
                    .large_file(n.size >= u64::from(u32::MAX) / 2);
                match n.kind {
                    NodeKind::Dir => w.add_directory(name, opts).map_err(|e| zip_err(&e, "write ZIP"))?,
                    _ => {
                        w.start_file(name, opts).map_err(|e| zip_err(&e, "write ZIP"))?;
                        if !vfs_stream(vfs, n, &mut w, ctl, &mut done)? {
                            report.cancelled = true;
                            return Ok((report, failed, None));
                        }
                        report.files += 1;
                        report.bytes += n.size;
                    }
                }
            }
            w.finish().map_err(|e| zip_err(&e, "finish ZIP"))?.done()?
        }
        PackFormat::TarGz => {
            let gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
            let mut w = tar::Writer::new(gz);
            for n in &nodes {
                let mtime = u64::try_from(n.mtime).unwrap_or(0);
                match n.kind {
                    NodeKind::Dir => w.dir(&n.name, mtime, n.mode).map_err(|e| io(&e, "write archive"))?,
                    _ => {
                        // tar needs the size up front (the one listed); the writer refuses data
                        // of another length.
                        let mut cancelled = false;
                        let r = vfs.with_reader(&n.at, u64::MAX, &mut |r| {
                            let mut guarded = CtlRead { inner: r, ctl: &mut *ctl, done: &mut done, cancelled: &mut cancelled };
                            w.file(&n.name, n.size, mtime, n.mode, &mut guarded).map_err(|e| io(&e, "write archive"))
                        });
                        if cancelled {
                            report.cancelled = true;
                            return Ok((report, failed, None));
                        }
                        r?;
                        report.files += 1;
                        report.bytes += n.size;
                    }
                }
            }
            let gz = w.finish().map_err(|e| io(&e, "write archive"))?;
            gz.finish().map_err(|e| io(&e, "finish gzip"))?
        }
    };
    Ok((report, failed, Some(finished)))
}

/// A reader that stops when the operation is cancelled and reports progress.
struct CtlRead<'a> {
    inner: &'a mut dyn Read,
    ctl: &'a mut dyn ExtractCtl,
    done: &'a mut u64,
    cancelled: &'a mut bool,
}

impl Read for CtlRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.ctl.cancelled() {
            *self.cancelled = true;
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        *self.done += n as u64;
        self.ctl.progress(*self.done);
        Ok(n)
    }
}
