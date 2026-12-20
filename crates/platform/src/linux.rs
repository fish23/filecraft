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
    finish_overwrite_open(fd, expected)
}

fn finish_overwrite_open(fd: OwnedFd, expected: FileIdentity) -> Result<std::fs::File, FcError> {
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

/// Free (for this user) and total bytes of the filesystem `path` is on.
pub fn fs_space(path: &RawPath) -> Result<(u64, u64), FcError> {
    let st = rustix::fs::statvfs(path.as_bytes()).map_err(|e| errno_error(e, "statvfs"))?;
    Ok((st.f_bavail.saturating_mul(st.f_frsize), st.f_blocks.saturating_mul(st.f_frsize)))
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

/// The kind of entry an `st_mode` describes.
pub fn kind_of_mode(mode: u32) -> EntryKind {
    kind_of(FileType::from_raw_mode(mode))
}

fn kind_of(file_type: FileType) -> EntryKind {
    match file_type {
        FileType::RegularFile => EntryKind::File,
        FileType::Directory => EntryKind::Dir,
        FileType::Symlink => EntryKind::Symlink,
        _ => EntryKind::Other,
    }
}

/// What confines a restricted session, carried by every directory handle opened from its root
/// (review P1, D-32): child directories are opened only with `openat2(RESOLVE_BENEATH |
/// RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS)`, and only on mounts that existed when the
/// session started (a mount that appears or is replaced later has a new mount ID and is
/// refused). Without `openat2` or mount IDs (`statx`, Linux ≥ 5.8) a confinement cannot be
/// created: fail closed.
#[derive(Debug)]
pub struct Confinement {
    mounts: std::collections::HashSet<u64>,
}

impl Confinement {
    /// Snapshot of the mounts existing now (`/proc/self/mountinfo`).
    pub fn snapshot() -> Result<Confinement, FcError> {
        if !resolve_beneath_supported() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "kernel-checked resolution (openat2) is unavailable; refusing (fail closed)"));
        }
        let text = std::fs::read_to_string("/proc/self/mountinfo")
            .map_err(|e| FcError::new(ErrorCode::UnsupportedContext, format!("mount table unavailable ({e}); refusing (fail closed)")))?;
        let mounts: std::collections::HashSet<u64> = text.lines().filter_map(|l| l.split(' ').next()?.parse().ok()).collect();
        if mounts.is_empty() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "empty mount table; refusing (fail closed)"));
        }
        Ok(Confinement { mounts })
    }

    fn check(&self, fd: impl std::os::fd::AsFd) -> Result<(), FcError> {
        let id = mount_id(fd)?;
        if self.mounts.contains(&id) {
            Ok(())
        } else {
            Err(FcError::new(ErrorCode::PolicyDenied, "a filesystem mounted after the session started is not entered"))
        }
    }
}

fn mount_id(fd: impl std::os::fd::AsFd) -> Result<u64, FcError> {
    let st = rustix::fs::statx(fd, "", AtFlags::EMPTY_PATH, rustix::fs::StatxFlags::MNT_ID).map_err(|e| errno_error(e, "statx"))?;
    if st.stx_mask & rustix::fs::StatxFlags::MNT_ID.bits() == 0 {
        return Err(FcError::new(ErrorCode::UnsupportedContext, "mount IDs unavailable (Linux < 5.8); refusing (fail closed)"));
    }
    Ok(st.stx_mnt_id)
}

fn single_name(name: &RawPath) -> Result<&[u8], FcError> {
    let n = name.as_bytes();
    if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
    }
    Ok(n)
}

/// An open directory. Every operation of FileCraft below a directory it was given goes through
/// handles and single entry names (review P1): renaming or swapping a path afterwards never
/// redirects it (TOCTOU, FC-SEC-02). A confined handle passes its confinement to every directory
/// opened from it.
#[derive(Debug)]
pub struct DirHandle {
    fd: OwnedFd,
    confinement: Option<std::sync::Arc<Confinement>>,
}

impl DirHandle {
    /// Opens an absolute directory path for interactive navigation (symlinks in the path are
    /// followed, as the user navigates them). Unconfined.
    pub fn open(path: &RawPath) -> Result<DirHandle, FcError> {
        require_absolute(path)?;
        let fd = rustix::fs::open(path.as_bytes(), DIR_FLAGS, Mode::empty()).map_err(|e| errno_error(e, "open directory"))?;
        Ok(DirHandle { fd, confinement: None })
    }

    /// This handle, confined: it and everything opened from it obey `c` (its own mount included).
    pub fn confine(self, c: std::sync::Arc<Confinement>) -> Result<DirHandle, FcError> {
        c.check(&self.fd)?;
        Ok(DirHandle { fd: self.fd, confinement: Some(c) })
    }

    pub fn is_confined(&self) -> bool {
        self.confinement.is_some()
    }

    /// A second handle to the same open directory (`dup`, close-on-exec), same confinement.
    pub fn try_clone(&self) -> Result<DirHandle, FcError> {
        let fd = rustix::io::fcntl_dupfd_cloexec(&self.fd, 0).map_err(|e| errno_error(e, "duplicate handle"))?;
        Ok(DirHandle { fd, confinement: self.confinement.clone() })
    }

    /// Device and inode of the open directory (identity pinning, ADDON Access Policy FC-AP-03).
    pub fn identity(&self) -> Result<FileIdentity, FcError> {
        let st = rustix::fs::fstat(&self.fd).map_err(|e| errno_error(e, "fstat"))?;
        Ok(FileIdentity { dev: st.st_dev, ino: st.st_ino })
    }

    /// Opens the child directory `name` (one component) without following a symlink. Confined:
    /// `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS)` and the mount
    /// check; unconfined: `openat(O_NOFOLLOW | O_DIRECTORY)`, the same for one plain component.
    /// A symlink is `PolicyDenied`.
    pub fn open_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        let n = single_name(name)?;
        let fd = match &self.confinement {
            Some(c) => {
                if !resolve_beneath_supported() {
                    return Err(FcError::new(
                        ErrorCode::UnsupportedContext,
                        "kernel-checked resolution (openat2) is unavailable; refusing (fail closed)",
                    ));
                }
                let how = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
                let fd = match rustix::fs::openat2(&self.fd, n, DIR_FLAGS, Mode::empty(), how) {
                    Ok(fd) => fd,
                    Err(Errno::LOOP) => return Err(symlink_not_followed()),
                    Err(e) => return Err(errno_error(e, "open directory")),
                };
                c.check(&fd)?;
                fd
            }
            None => match rustix::fs::openat(&self.fd, n, DIR_FLAGS | OFlags::NOFOLLOW, Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::LOOP) => return Err(symlink_not_followed()),
                // O_NOFOLLOW|O_DIRECTORY on a symlink can also report ENOTDIR.
                Err(Errno::NOTDIR) if self.entry_kind(n) == Some(EntryKind::Symlink) => return Err(symlink_not_followed()),
                Err(e) => return Err(errno_error(e, "open directory")),
            },
        };
        Ok(DirHandle { fd, confinement: self.confinement.clone() })
    }

    fn entry_kind(&self, n: &[u8]) -> Option<EntryKind> {
        rustix::fs::statat(&self.fd, n, AtFlags::SYMLINK_NOFOLLOW).ok().map(|st| kind_of(FileType::from_raw_mode(st.st_mode)))
    }

    /// Creates the child directory `name` and opens it without following symlinks; an existing
    /// directory of that name is opened instead (pending grants, FC-AP-03).
    pub fn create_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        match rustix::fs::mkdirat(&self.fd, single_name(name)?, Mode::from_raw_mode(0o777)) {
            Ok(()) | Err(Errno::EXIST) => self.open_dir_nofollow(name),
            Err(e) => Err(errno_error(e, "create directory")),
        }
    }

    /// Creates the child directory `name` with `mode` (umask applies); never replaces anything.
    pub fn create_dir(&self, name: &RawPath, mode: u32) -> Result<(), FcError> {
        rustix::fs::mkdirat(&self.fd, single_name(name)?, Mode::from_raw_mode(mode)).map_err(|e| errno_error(e, "create directory"))
    }

    /// Opens a regular file of this directory for reading; a symlink is never followed and a
    /// FIFO, socket or device is refused at once (see `open_regular_at`).
    pub fn open_file(&self, name: &RawPath) -> Result<std::fs::File, FcError> {
        self.open_file_stamped(name).map(|(f, _)| f)
    }

    /// [`DirHandle::open_file`] with the file's stamp (for "did it change?" checks).
    pub fn open_file_stamped(&self, name: &RawPath) -> Result<(std::fs::File, FileStamp), FcError> {
        let (f, st) = open_regular_at(&self.fd, single_name(name)?, false)?;
        if let Some(c) = &self.confinement {
            c.check(&f)?; // a file bind-mounted later is not read
        }
        Ok((f, st))
    }

    /// Creates the new regular file `name` exclusively (`O_CREAT | O_EXCL | O_NOFOLLOW`): an
    /// existing entry, a symlink included, is never followed or replaced.
    pub fn create_file(&self, name: &RawPath, mode: u32) -> Result<std::fs::File, FcError> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.fd, single_name(name)?, flags, Mode::from_raw_mode(mode)).map_err(|e| errno_error(e, "create file"))?;
        Ok(std::fs::File::from(fd))
    }

    /// [`DirHandle::create_file`] opened for reading and writing (archives being written seek).
    pub fn create_file_rw(&self, name: &RawPath, mode: u32) -> Result<std::fs::File, FcError> {
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.fd, single_name(name)?, flags, Mode::from_raw_mode(mode)).map_err(|e| errno_error(e, "create file"))?;
        Ok(std::fs::File::from(fd))
    }

    /// Opens the regular file `name` for appending, creating it (`mode`) when missing; a symlink
    /// is never followed and anything but a regular file is refused (append-only journals).
    pub fn open_append(&self, name: &RawPath, mode: u32) -> Result<std::fs::File, FcError> {
        let flags = OFlags::WRONLY | OFlags::APPEND | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.fd, single_name(name)?, flags, Mode::from_raw_mode(mode))
            .map_err(|e| if e == Errno::LOOP { symlink_not_followed() } else { errno_error(e, "open for append") })?;
        let st = rustix::fs::fstat(&fd).map_err(|e| errno_error(e, "fstat"))?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(not_regular());
        }
        let fl = rustix::fs::fcntl_getfl(&fd).map_err(|e| errno_error(e, "fcntl"))?;
        rustix::fs::fcntl_setfl(&fd, fl - OFlags::NONBLOCK).map_err(|e| errno_error(e, "fcntl"))?;
        Ok(std::fs::File::from(fd))
    }

    /// Publishes the finished file `stage` under `name` without ever replacing an existing entry
    /// (`linkat`, falling back to `renameat2(RENAME_NOREPLACE)` where hard links are not
    /// supported), then removes the staging name. An existing `name` is `AlreadyExists`.
    pub fn publish_new(&self, stage: &RawPath, name: &RawPath) -> Result<(), FcError> {
        match self.link(stage, self, name) {
            Ok(()) => {
                let _ = self.unlink(stage);
                Ok(())
            }
            Err(e) if e.code == ErrorCode::AlreadyExists => Err(e),
            Err(_) => self.rename(stage, self, name, false),
        }?;
        let _ = self.sync();
        Ok(())
    }

    /// Opens the existing regular file `name` for a direct overwrite (FC-FS-09) and truncates it,
    /// only if it is still the file that was examined (see [`open_existing_for_overwrite`]).
    pub fn open_for_overwrite(&self, name: &RawPath, expected: FileIdentity) -> Result<std::fs::File, FcError> {
        let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.fd, single_name(name)?, flags, Mode::empty())
            .map_err(|e| if e == Errno::LOOP { symlink_not_followed() } else { errno_error(e, "open target") })?;
        finish_overwrite_open(fd, expected)
    }

    /// The entry `name` of this directory with `lstat` semantics (a symlink is not followed).
    pub fn entry(&self, name: &RawPath) -> Result<Entry, FcError> {
        let st = rustix::fs::statat(&self.fd, single_name(name)?, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| errno_error(e, "lstat"))?;
        Ok(entry_of(name.clone(), &st))
    }

    /// The `lstat` stamp of entry `name`; `None` when there is no such entry.
    pub fn stamp(&self, name: &RawPath) -> Result<Option<FileStamp>, FcError> {
        match rustix::fs::statat(&self.fd, single_name(name)?, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => Ok(Some(stamp_of(&st))),
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(errno_error(e, "lstat")),
        }
    }

    /// Whether entry `name` exists (`lstat`; any other error counts as existing: never assume a
    /// free name that might not be).
    pub fn exists(&self, name: &RawPath) -> bool {
        !matches!(self.stamp(name), Ok(None))
    }

    /// Removes the non-directory entry `name` (a symlink itself, never its target).
    pub fn unlink(&self, name: &RawPath) -> Result<(), FcError> {
        rustix::fs::unlinkat(&self.fd, single_name(name)?, AtFlags::empty()).map_err(|e| errno_error(e, "remove"))
    }

    /// Removes `name` and, for a directory, everything below it, through handles only; symlinks
    /// are removed, never followed. Confined handles never enter a later mount.
    pub fn remove_tree(&self, name: &RawPath) -> Result<(), FcError> {
        let n = single_name(name)?;
        let st = rustix::fs::statat(&self.fd, n, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| errno_error(e, "remove"))?;
        if FileType::from_raw_mode(st.st_mode) != FileType::Directory {
            return self.unlink(name);
        }
        let dir = self.open_dir_nofollow(name)?;
        for e in dir.list()? {
            dir.remove_tree(&e.name)?;
        }
        rustix::fs::unlinkat(&self.fd, n, AtFlags::REMOVEDIR).map_err(|e| errno_error(e, "remove directory"))
    }

    /// Removes the directory `name` when it is empty; `false` when it is not.
    pub fn remove_empty_dir(&self, name: &RawPath) -> Result<bool, FcError> {
        match rustix::fs::unlinkat(&self.fd, single_name(name)?, AtFlags::REMOVEDIR) {
            Ok(()) => Ok(true),
            Err(Errno::NOTEMPTY | Errno::EXIST) => Ok(false),
            Err(e) => Err(errno_error(e, "remove directory")),
        }
    }

    /// Renames entry `name` to `to_name` in directory `to` (`renameat2`). Without `replace` an
    /// existing target is never replaced (`RENAME_NOREPLACE`); with it, it is replaced in one
    /// atomic step. Only names change: nothing is followed.
    pub fn rename(&self, name: &RawPath, to: &DirHandle, to_name: &RawPath, replace: bool) -> Result<(), FcError> {
        let flags = if replace { rustix::fs::RenameFlags::empty() } else { rustix::fs::RenameFlags::NOREPLACE };
        rustix::fs::renameat_with(&self.fd, single_name(name)?, &to.fd, single_name(to_name)?, flags).map_err(rename_error)
    }

    /// Gives the file `name` the second name `to_name` in `to` (`linkat`, never following a
    /// symlink); an existing `to_name` is `AlreadyExists` (no-clobber publish).
    pub fn link(&self, name: &RawPath, to: &DirHandle, to_name: &RawPath) -> Result<(), FcError> {
        rustix::fs::linkat(&self.fd, single_name(name)?, &to.fd, single_name(to_name)?, AtFlags::empty()).map_err(|e| errno_error(e, "link"))
    }

    /// Creates the symlink `name` with content `target` (never replacing anything).
    pub fn symlink(&self, target: &RawPath, name: &RawPath) -> Result<(), FcError> {
        rustix::fs::symlinkat(target.as_bytes(), &self.fd, single_name(name)?).map_err(|e| errno_error(e, "create link"))
    }

    /// The content of the symlink `name`.
    pub fn read_link(&self, name: &RawPath) -> Result<RawPath, FcError> {
        rustix::fs::readlinkat(&self.fd, single_name(name)?, Vec::new())
            .map(|c| RawPath::from_bytes(c.into_bytes()))
            .map_err(|e| errno_error(e, "read link"))
    }

    /// Flushes the directory's entries to storage (after a rename or link).
    pub fn sync(&self) -> Result<(), FcError> {
        rustix::fs::fsync(&self.fd).map_err(|e| errno_error(e, "fsync directory"))
    }

    /// Whether this process may create, rename and remove entries in this directory (write and
    /// search permission by the effective IDs, `faccessat(AT_EACCESS)`; a read-only mount
    /// counts as not writable). A pre-check only: the operation itself decides.
    pub fn can_change_entries(&self) -> bool {
        rustix::fs::accessat(&self.fd, ".", rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK, AtFlags::EACCESS).is_ok()
    }

    /// Bytes available to unprivileged writers on this directory's filesystem.
    pub fn free_bytes(&self) -> Result<u64, FcError> {
        let st = rustix::fs::fstatvfs(&self.fd).map_err(|e| errno_error(e, "statvfs"))?;
        Ok(st.f_bavail.saturating_mul(st.f_frsize))
    }

    /// Available and total bytes of this directory's filesystem (for free-space reserves).
    pub fn fs_space(&self) -> Result<(u64, u64), FcError> {
        let st = rustix::fs::fstatvfs(&self.fd).map_err(|e| errno_error(e, "statvfs"))?;
        Ok((st.f_bavail.saturating_mul(st.f_frsize), st.f_blocks.saturating_mul(st.f_frsize)))
    }

    /// What entry `name` occupies: max(size, allocated blocks) (`lstat`, quotas).
    pub fn allocated(&self, name: &RawPath) -> Result<u64, FcError> {
        let st = rustix::fs::statat(&self.fd, single_name(name)?, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| errno_error(e, "lstat"))?;
        let blocks = u64::try_from(st.st_blocks).unwrap_or(0).saturating_mul(512);
        Ok(u64::try_from(st.st_size).unwrap_or(0).max(blocks))
    }

    /// Sets this directory's own permission bits and modification time (after copying into it).
    pub fn set_mode_and_mtime(&self, mode: u32, mtime_ns: Option<i128>) -> Result<(), FcError> {
        rustix::fs::fchmod(&self.fd, Mode::from_raw_mode(mode & 0o7777)).map_err(|e| errno_error(e, "chmod"))?;
        if let Some(ns) = mtime_ns {
            let ts = rustix::fs::Timespec {
                tv_sec: i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0),
                tv_nsec: i64::try_from(ns.rem_euclid(1_000_000_000)).unwrap_or(0) as _,
            };
            let omit = rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_OMIT };
            rustix::fs::futimens(&self.fd, &rustix::fs::Timestamps { last_access: omit, last_modification: ts })
                .map_err(|e| errno_error(e, "set time"))?;
        }
        Ok(())
    }

    /// Stages a new file beside `name`, lets `fill` write it, flushes it, runs `check` (e.g. "the
    /// source is unchanged") and publishes it (review P1, B3): without `replace` by `linkat`
    /// (an existing `name` is never replaced: `AlreadyExists`); with `replace`, by an atomic
    /// rename over `name`, only while `name` is still the file examined (`StaleGeneration`
    /// otherwise). Names only: nothing is ever written through a symlink. The staging file has a
    /// name `fc_atomic::sweep_temp_files` recognises (crash recovery) and is removed on failure.
    pub fn publish(
        &self,
        name: &RawPath,
        replace: Option<FileIdentity>,
        mode: u32,
        fill: &mut dyn FnMut(&mut std::fs::File) -> Result<(), FcError>,
        check: &mut dyn FnMut() -> Result<(), FcError>,
    ) -> Result<(), FcError> {
        let n = single_name(name)?;
        let stem = String::from_utf8_lossy(n).into_owned();
        let stage = loop {
            let candidate = RawPath::from_bytes(fc_atomic::temp_name(&stem).into_bytes());
            match self.create_file(&candidate, mode) {
                Ok(f) => break (candidate, f),
                Err(e) if e.code == ErrorCode::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let (stage_name, mut file) = stage;
        let ours = file.metadata().map(|m| {
            use std::os::unix::fs::MetadataExt;
            (m.dev(), m.ino())
        });
        let remove_stage = || {
            if let (Ok(ours), Ok(Some(now))) = (&ours, self.stamp(&stage_name))
                && (now.dev, now.ino) == *ours
            {
                let _ = self.unlink(&stage_name);
            }
        };
        let result = (|| {
            fill(&mut file)?;
            file.sync_all().map_err(|e| io_error(&e, "fsync"))?;
            check()?;
            match replace {
                None => match self.link(&stage_name, self, name) {
                    Ok(()) => Ok(()),
                    Err(e) if e.code == ErrorCode::AlreadyExists => Err(e),
                    // No hard links on this filesystem: a rename that never replaces.
                    Err(_) => self.rename(&stage_name, self, name, false),
                },
                Some(examined) => {
                    match self.stamp(name)? {
                        Some(now)
                            if (FileIdentity { dev: now.dev, ino: now.ino }) == examined
                                && FileType::from_raw_mode(now.mode) == FileType::RegularFile => {}
                        _ => return Err(FcError::new(ErrorCode::StaleGeneration, "the target was replaced after it was checked; not overwritten")),
                    }
                    self.rename(&stage_name, self, name, true)
                }
            }
        })();
        // After a link the stage is a second name of the published file; after a rename it is
        // gone. Either way, nothing of ours stays under the staging name.
        remove_stage();
        result?;
        let _ = self.sync();
        Ok(())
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
                Ok(st) => entries.push(entry_of(raw_name, &st)),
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

fn entry_of(name: RawPath, st: &rustix::fs::Stat) -> Entry {
    Entry {
        name,
        kind: kind_of(FileType::from_raw_mode(st.st_mode)),
        size: u64::try_from(st.st_size).map_or(Field::Unknown, Field::Known),
        modified_ns: Field::Known(i128::from(st.st_mtime) * 1_000_000_000 + i128::from(st.st_mtime_nsec)),
        mode: Field::Known(st.st_mode & 0o7777),
        identity: Some(FileIdentity { dev: st.st_dev, ino: st.st_ino }),
    }
}
