//! Linux backend: directory handles, kernel-checked roots, raw names (FC-SEC-02, FC-MOD-01).

use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, FileIdentity, RawPath};
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;

use crate::Capabilities;

const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

fn errno_error(e: Errno, what: &str) -> FcError {
    let code = match e {
        Errno::NOENT => ErrorCode::NotFound,
        Errno::NOTDIR => ErrorCode::NotADirectory,
        Errno::ACCESS | Errno::PERM => ErrorCode::PermissionDenied,
        Errno::XDEV => ErrorCode::OutsideRoot,
        Errno::EXIST => ErrorCode::AlreadyExists,
        Errno::NOSPC | Errno::DQUOT => ErrorCode::NoSpace,
        Errno::NAMETOOLONG | Errno::INVAL => ErrorCode::InvalidParams,
        _ => ErrorCode::Io,
    };
    FcError::new(code, format!("{what}: {e}"))
}

/// Probes `openat2` once; old kernels (< 5.6) or seccomp filters report ENOSYS/EPERM.
fn resolve_beneath_supported() -> bool {
    static PROBE: OnceLock<bool> = OnceLock::new();
    *PROBE.get_or_init(|| rustix::fs::openat2(CWD, ".", DIR_FLAGS, Mode::empty(), ResolveFlags::BENEATH).is_ok())
}

pub fn capabilities() -> Capabilities {
    Capabilities { fd_relative_open: true, resolve_beneath: resolve_beneath_supported(), posix_mode: true, symlinks: true, case_sensitive: true }
}

pub fn raw_to_path(raw: &RawPath) -> PathBuf {
    PathBuf::from(OsString::from_vec(raw.as_bytes().to_vec()))
}

pub fn path_to_raw(path: &Path) -> RawPath {
    RawPath::from_bytes(path.as_os_str().as_bytes().to_vec())
}

/// What identifies a file's content state for "did it change?" checks (FC-FS-03, FC-MOD-02).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileStamp {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
    pub mode: u32,
}

fn stamp_of(st: &rustix::fs::Stat) -> FileStamp {
    FileStamp {
        dev: st.st_dev,
        ino: st.st_ino,
        size: u64::try_from(st.st_size).unwrap_or(0),
        mtime_ns: i128::from(st.st_mtime) * 1_000_000_000 + i128::from(st.st_mtime_nsec),
        ctime_ns: i128::from(st.st_ctime) * 1_000_000_000 + i128::from(st.st_ctime_nsec),
        mode: st.st_mode,
    }
}

fn symlink_not_followed() -> FcError {
    FcError::new(ErrorCode::PolicyDenied, "symbolic link is not followed")
}

fn not_regular() -> FcError {
    FcError::new(ErrorCode::InvalidParams, "not a regular file (directories, FIFOs, sockets and devices are not opened as content)")
}

/// The one way FileCraft opens file *content* for reading (review P5): `path` relative to `dir`
/// (`CWD` for an absolute or cwd-relative path). Never blocks and never has the side effects of
/// opening a FIFO or a device:
///
/// 1. `statat` first: anything but a regular file is refused without being opened (a symlink with
///    `follow == false` is `PolicyDenied`);
/// 2. `openat` with `O_NONBLOCK | O_NOCTTY` (and `O_NOFOLLOW` unless `follow`), so an entry
///    swapped for a FIFO in between still does not make the open wait;
/// 3. `fstat` of the open descriptor decides (a swap between 1 and 2 is caught here);
/// 4. `O_NONBLOCK` is cleared: reads behave as on any ordinary file.
fn open_regular_at(dir: impl std::os::fd::AsFd, path: &[u8], follow: bool) -> Result<(std::fs::File, FileStamp), FcError> {
    let at = if follow { AtFlags::empty() } else { AtFlags::SYMLINK_NOFOLLOW };
    let pre = rustix::fs::statat(&dir, path, at).map_err(|e| errno_error(e, "open file"))?;
    match FileType::from_raw_mode(pre.st_mode) {
        FileType::RegularFile => {}
        FileType::Symlink => return Err(symlink_not_followed()),
        _ => return Err(not_regular()),
    }
    let mut flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    if !follow {
        flags |= OFlags::NOFOLLOW;
    }
    let fd = rustix::fs::openat(&dir, path, flags, Mode::empty())
        .map_err(|e| if e == Errno::LOOP { symlink_not_followed() } else { errno_error(e, "open file") })?;
    let st = rustix::fs::fstat(&fd).map_err(|e| errno_error(e, "fstat"))?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(not_regular());
    }
    let fl = rustix::fs::fcntl_getfl(&fd).map_err(|e| errno_error(e, "fcntl"))?;
    rustix::fs::fcntl_setfl(&fd, fl - OFlags::NONBLOCK).map_err(|e| errno_error(e, "fcntl"))?;
    Ok((std::fs::File::from(fd), stamp_of(&st)))
}

/// Opens a regular file for reading without following a final symlink, with its stamp. A FIFO,
/// socket or device is refused at once (never opened, never waited on).
pub fn open_file_nofollow(path: &Path) -> Result<(std::fs::File, FileStamp), FcError> {
    open_regular_at(CWD, path.as_os_str().as_bytes(), false)
}

/// Opens a regular file for reading as the user navigates (symlinks are followed); a FIFO,
/// socket or device is refused at once.
pub fn open_file_follow(path: &Path) -> Result<(std::fs::File, FileStamp), FcError> {
    open_regular_at(CWD, path.as_os_str().as_bytes(), true)
}

/// Opens the existing regular file `path` for a direct overwrite (FC-FS-09) and truncates it, but
/// only if it is still the file that was examined (`dev`, `ino`): never through a symlink, never a
/// file swapped in after the collision check (it would be truncated instead), never a FIFO or a
/// device. A changed target is `StaleGeneration` and is left untouched.
pub fn open_existing_for_overwrite(path: &Path, expected: FileIdentity) -> Result<std::fs::File, FcError> {
    let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty())
        .map_err(|e| if e == Errno::LOOP { symlink_not_followed() } else { errno_error(e, "open target") })?;
    let st = rustix::fs::fstat(&fd).map_err(|e| errno_error(e, "fstat"))?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(not_regular());
    }
    if (FileIdentity { dev: st.st_dev, ino: st.st_ino }) != expected {
        return Err(FcError::new(ErrorCode::StaleGeneration, "the target was replaced after it was checked; not overwritten"));
    }
    let fl = rustix::fs::fcntl_getfl(&fd).map_err(|e| errno_error(e, "fcntl"))?;
    rustix::fs::fcntl_setfl(&fd, fl - OFlags::NONBLOCK).map_err(|e| errno_error(e, "fcntl"))?;
    rustix::fs::ftruncate(&fd, 0).map_err(|e| errno_error(e, "truncate target"))?;
    Ok(std::fs::File::from(fd))
}

/// `lstat` stamp of a path.
pub fn lstat_stamp(path: &Path) -> Result<FileStamp, FcError> {
    rustix::fs::lstat(path).map(|st| stamp_of(&st)).map_err(|e| errno_error(e, "lstat"))
}

fn rename_error(e: Errno) -> FcError {
    if e == Errno::XDEV { FcError::new(ErrorCode::CrossDevice, "source and target are on different filesystems") } else { errno_error(e, "rename") }
}

/// Renames without ever replacing an existing target (`renameat2(RENAME_NOREPLACE)`).
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), FcError> {
    rustix::fs::renameat_with(CWD, from, CWD, to, rustix::fs::RenameFlags::NOREPLACE).map_err(rename_error)
}

/// Renames over an existing target atomically (the old target is replaced in one step).
pub fn rename_replace(from: &Path, to: &Path) -> Result<(), FcError> {
    rustix::fs::rename(from, to).map_err(rename_error)
}

/// Bytes available to unprivileged writers on the filesystem holding `path`.
pub fn free_bytes(path: &Path) -> Result<u64, FcError> {
    let st = rustix::fs::statvfs(path).map_err(|e| errno_error(e, "statvfs"))?;
    Ok(st.f_bavail.saturating_mul(st.f_frsize))
}

/// The real user ID (for `$topdir/.Trash-$uid`).
pub fn current_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// Maps an `io::Error` from std/fc-atomic to a structured error.
pub fn io_error(e: &std::io::Error, what: &str) -> FcError {
    match e.raw_os_error() {
        Some(n) => errno_error(Errno::from_raw_os_error(n), what),
        None => {
            let code = match e.kind() {
                std::io::ErrorKind::NotFound => ErrorCode::NotFound,
                std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
                std::io::ErrorKind::AlreadyExists => ErrorCode::AlreadyExists,
                std::io::ErrorKind::InvalidInput => ErrorCode::InvalidParams,
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => ErrorCode::NoSpace,
                _ => ErrorCode::Io,
            };
            FcError::new(code, format!("{what}: {e}"))
        }
    }
}

/// `base/name` for a single entry name (no separators in `name`).
pub fn join(base: &RawPath, name: &RawPath) -> Result<RawPath, FcError> {
    let n = name.as_bytes();
    if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
    }
    let mut v = base.as_bytes().to_vec();
    if v.last() != Some(&b'/') {
        v.push(b'/');
    }
    v.extend_from_slice(n);
    Ok(RawPath::from_bytes(v))
}

/// Parent directory and the last component of an absolute path; `None` at `/`.
pub fn split_parent(path: &RawPath) -> Option<(RawPath, RawPath)> {
    let comps = components(path.as_bytes()).ok()?;
    let (last, rest) = comps.split_last()?;
    let mut parent = b"/".to_vec();
    parent.extend_from_slice(&rest.join(&b'/'));
    Some((RawPath::from_bytes(parent), RawPath::from_bytes(last.to_vec())))
}

/// Hidden by Linux convention: the name starts with a dot.
pub fn is_hidden(name: &RawPath) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

/// Path components, skipping empty and `.` ones. `Err` on `..` (never resolved lexically).
fn components(bytes: &[u8]) -> Result<Vec<&[u8]>, FcError> {
    let mut out = Vec::new();
    for c in bytes.split(|&b| b == b'/') {
        match c {
            b"" | b"." => {}
            b".." => return Err(FcError::new(ErrorCode::OutsideRoot, "`..` components are not allowed")),
            c => out.push(c),
        }
    }
    Ok(out)
}

fn require_absolute(path: &RawPath) -> Result<(), FcError> {
    if path.as_bytes().first() == Some(&b'/') { Ok(()) } else { Err(FcError::new(ErrorCode::InvalidParams, "an absolute path is required")) }
}

fn kind_of(file_type: FileType) -> EntryKind {
    match file_type {
        FileType::RegularFile => EntryKind::File,
        FileType::Directory => EntryKind::Dir,
        FileType::Symlink => EntryKind::Symlink,
        _ => EntryKind::Other,
    }
}

/// An open directory. Operations go through the handle, so renaming the path afterwards does
/// not redirect them (TOCTOU, FC-SEC-02).
#[derive(Debug)]
pub struct DirHandle {
    fd: OwnedFd,
}

impl DirHandle {
    /// Opens an absolute directory path for interactive navigation (symlinks in the path are
    /// followed, as the user navigates them).
    pub fn open(path: &RawPath) -> Result<DirHandle, FcError> {
        require_absolute(path)?;
        let fd = rustix::fs::open(path.as_bytes(), DIR_FLAGS, Mode::empty()).map_err(|e| errno_error(e, "open directory"))?;
        Ok(DirHandle { fd })
    }

    /// A second handle to the same open directory (`dup`, close-on-exec).
    pub fn try_clone(&self) -> Result<DirHandle, FcError> {
        let fd = rustix::io::fcntl_dupfd_cloexec(&self.fd, 0).map_err(|e| errno_error(e, "duplicate handle"))?;
        Ok(DirHandle { fd })
    }

    /// Device and inode of the open directory (identity pinning, ADDON Access Policy FC-AP-03).
    pub fn identity(&self) -> Result<FileIdentity, FcError> {
        let st = rustix::fs::fstat(&self.fd).map_err(|e| errno_error(e, "fstat"))?;
        Ok(FileIdentity { dev: st.st_dev, ino: st.st_ino })
    }

    /// Opens the child directory `name` (one component) beneath this handle without following any
    /// symlink or magic link (`openat2`, `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS |
    /// RESOLVE_NO_MAGICLINKS`). A symlink is `PolicyDenied`; without `openat2` it fails closed.
    pub fn open_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        let n = name.as_bytes();
        if n.is_empty() || n.contains(&b'/') || n == b"." || n == b".." {
            return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
        }
        if !resolve_beneath_supported() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "kernel-checked resolution (openat2) is unavailable; refusing (fail closed)"));
        }
        let how = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
        match rustix::fs::openat2(&self.fd, n, DIR_FLAGS, Mode::empty(), how) {
            Ok(fd) => Ok(DirHandle { fd }),
            Err(Errno::LOOP) => Err(FcError::new(ErrorCode::PolicyDenied, "symbolic link is not followed")),
            Err(e) => Err(errno_error(e, "open directory")),
        }
    }

    /// Creates the child directory `name` (one component) and opens it without following
    /// symlinks; an existing directory of that name is opened instead (pending grants, FC-AP-03).
    pub fn create_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        match rustix::fs::mkdirat(&self.fd, name.as_bytes(), Mode::from_raw_mode(0o777)) {
            Ok(()) | Err(Errno::EXIST) => self.open_dir_nofollow(name),
            Err(e) => Err(errno_error(e, "create directory")),
        }
    }

    /// Opens a regular file of this directory for reading; a symlink is never followed and a
    /// FIFO, socket or device is refused at once (see `open_regular_at`).
    pub fn open_file(&self, name: &RawPath) -> Result<std::fs::File, FcError> {
        let n = name.as_bytes();
        if n.is_empty() || n.contains(&b'/') || n == b"." || n == b".." {
            return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
        }
        open_regular_at(&self.fd, n, false).map(|(f, _)| f)
    }

    /// The entry `name` of this directory with `lstat` semantics (a symlink is not followed).
    pub fn entry(&self, name: &RawPath) -> Result<Entry, FcError> {
        let st = rustix::fs::statat(&self.fd, name.as_bytes(), AtFlags::SYMLINK_NOFOLLOW).map_err(|e| errno_error(e, "lstat"))?;
        Ok(Entry {
            name: name.clone(),
            kind: kind_of(FileType::from_raw_mode(st.st_mode)),
            size: u64::try_from(st.st_size).map_or(Field::Unknown, Field::Known),
            modified_ns: Field::Known(i128::from(st.st_mtime) * 1_000_000_000 + i128::from(st.st_mtime_nsec)),
            mode: Field::Known(st.st_mode & 0o7777),
            identity: Some(FileIdentity { dev: st.st_dev, ino: st.st_ino }),
        })
    }

    /// Lists entries with `lstat` semantics: symbolic links are reported, never followed.
    pub fn list(&self) -> Result<Vec<Entry>, FcError> {
        let mut all = Vec::new();
        self.list_batches(usize::MAX, |batch| {
            all.extend(batch);
            true
        })?;
        Ok(all)
    }

    /// Lists in batches of at most `batch` entries; `sink` returns `false` to stop early
    /// (cancellation). An entry that disappears between reading the directory and `lstat` is left
    /// out; any other metadata failure is reported per field.
    pub fn list_batches(&self, batch: usize, mut sink: impl FnMut(Vec<Entry>) -> bool) -> Result<(), FcError> {
        let dir = Dir::read_from(&self.fd).map_err(|e| errno_error(e, "read directory"))?;
        let mut entries = Vec::new();
        for item in dir {
            let item = item.map_err(|e| errno_error(e, "read directory"))?;
            let name = item.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            let raw_name = RawPath::from_bytes(name.to_vec());
            match rustix::fs::statat(&self.fd, item.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => entries.push(Entry {
                    name: raw_name,
                    kind: kind_of(FileType::from_raw_mode(st.st_mode)),
                    size: u64::try_from(st.st_size).map_or(Field::Unknown, Field::Known),
                    modified_ns: Field::Known(i128::from(st.st_mtime) * 1_000_000_000 + i128::from(st.st_mtime_nsec)),
                    mode: Field::Known(st.st_mode & 0o7777),
                    identity: Some(FileIdentity { dev: st.st_dev, ino: st.st_ino }),
                }),
                Err(Errno::NOENT) => continue,
                Err(e) => {
                    let code = errno_error(e, "lstat").code;
                    entries.push(Entry {
                        name: raw_name,
                        kind: kind_of(item.file_type()),
                        size: Field::Error(code),
                        modified_ns: Field::Error(code),
                        mode: Field::Error(code),
                        identity: None,
                    });
                }
            }
            if entries.len() >= batch && !sink(std::mem::take(&mut entries)) {
                return Ok(());
            }
        }
        sink(entries);
        Ok(())
    }
}

/// An automation root (FC-SEC-01): a directory handle plus its absolute path. Paths are mapped
/// by components and opened beneath the handle with kernel enforcement (`RESOLVE_BENEATH`,
/// `RESOLVE_NO_MAGICLINKS`). Without kernel support the root fails closed.
#[derive(Debug)]
pub struct Root {
    dir: DirHandle,
    components: Vec<Vec<u8>>,
}

impl Root {
    pub fn open(path: &RawPath) -> Result<Root, FcError> {
        require_absolute(path)?;
        let components = components(path.as_bytes())?.into_iter().map(<[u8]>::to_vec).collect();
        Ok(Root { dir: DirHandle::open(path)?, components })
    }

    /// The path relative to the root (`.` for the root itself); `OutsideRoot` otherwise.
    pub fn relative(&self, path: &RawPath) -> Result<RawPath, FcError> {
        require_absolute(path)?;
        let comps = components(path.as_bytes())?;
        let inside = comps.len() >= self.components.len() && comps.iter().zip(&self.components).all(|(a, b)| *a == b.as_slice());
        if !inside {
            return Err(FcError::new(ErrorCode::OutsideRoot, "path is outside the automation root"));
        }
        let rest = &comps[self.components.len()..];
        Ok(RawPath::from_bytes(if rest.is_empty() { b".".to_vec() } else { rest.join(&b'/') }))
    }

    /// Opens a directory inside the root; symlinks may not leave it.
    pub fn open_dir(&self, path: &RawPath) -> Result<DirHandle, FcError> {
        if !resolve_beneath_supported() {
            return Err(FcError::new(
                ErrorCode::UnsupportedContext,
                "kernel-checked root resolution (openat2) is unavailable; refusing (fail closed)",
            ));
        }
        let rel = self.relative(path)?;
        let fd = rustix::fs::openat2(&self.dir.fd, rel.as_bytes(), DIR_FLAGS, Mode::empty(), ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS)
            .map_err(|e| errno_error(e, "open directory in root"))?;
        Ok(DirHandle { fd })
    }
}
