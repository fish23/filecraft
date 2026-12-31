//! Windows backend: `DirHandle` over `filecraft-winfs`. Paths are in FileCraft's own form
//! (`/C:/Users`, `/UNC/server/share`); `/` is a directory of its own whose entries are the drives.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, FileIdentity, RawPath};
use filecraft_winfs::{Dir, Identity, Info, Kind, is_link_refused, path as winpath};

use crate::names::{require_absolute, single_name, split_parent};
use crate::sys::Confinement;

/// The type bits of `st_mode`, which the rest of FileCraft knows files by. Windows has no
/// permission bits: they stay zero here and `Unknown` in an [`Entry`].
const MODE_FILE: u32 = 0o100_000;
const MODE_DIR: u32 = 0o040_000;
const MODE_LINK: u32 = 0o120_000;

/// A Windows path as programs and people know it (`C:\a`). Only one that Windows would then read
/// as something else (a trailing dot, `CON`) keeps its `\\?\`. A single name stays a name.
pub fn raw_to_path(raw: &RawPath) -> PathBuf {
    let bytes = raw.as_bytes();
    let wide = match winpath::to_windows(bytes) {
        Ok(wide) => {
            let mut names = bytes.split(|&b| b == b'/').filter(|n| !n.is_empty());
            let ordinary = names.all(|n| n.ends_with(b":") || winpath::decode(n).is_ok_and(|n| winpath::new_name(&n).is_ok()));
            let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
            match (ordinary, wide.strip_prefix(text(r"\\?\UNC\").as_slice()), wide.strip_prefix(text(r"\\?\").as_slice())) {
                (true, Some(share), _) => [text(r"\\").as_slice(), share].concat(),
                (true, None, Some(plain)) => plain.to_vec(),
                _ => wide,
            }
        }
        Err(_) => {
            let text = String::from_utf8_lossy(bytes);
            winpath::decode(bytes).unwrap_or_else(|_| text.encode_utf16().collect())
        }
    };
    OsString::from_wide(&wide).into()
}

/// FileCraft's form of a path; a relative one or a name keeps its meaning, with `/`.
pub fn path_to_raw(path: &Path) -> RawPath {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let bytes = winpath::from_windows(&wide).unwrap_or_else(|_| {
        let slashes: Vec<u16> = wide.iter().map(|&u| if u == u16::from(b'\\') { u16::from(b'/') } else { u }).collect();
        winpath::encode(&slashes)
    });
    RawPath::from_bytes(bytes)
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

/// NTFS has 64-bit numbers. The 128 bits of ReFS are folded: two files of one volume could only
/// share a number by chance, and every check compares it with sizes and times too.
fn identity_of(i: Identity) -> FileIdentity {
    let (high, low) = ((i.file >> 64) as u64, i.file as u64);
    FileIdentity { dev: i.volume, ino: low ^ high.rotate_left(32) }
}

fn mode_of(kind: Kind) -> u32 {
    match kind {
        Kind::File => MODE_FILE,
        Kind::Dir => MODE_DIR,
        Kind::Link => MODE_LINK,
    }
}

fn stamp_of(i: &Info) -> FileStamp {
    let FileIdentity { dev, ino } = identity_of(i.identity);
    FileStamp { dev, ino, size: i.size, mtime_ns: i.modified_ns, ctime_ns: i.changed_ns, mode: mode_of(i.kind) }
}

fn entry_of(name: RawPath, i: &Info) -> Entry {
    Entry {
        name,
        kind: kind_of_mode(mode_of(i.kind)),
        size: Field::Known(i.size),
        modified_ns: Field::Known(i.modified_ns),
        mode: Field::Unknown,
        identity: Some(identity_of(i.identity)),
    }
}

/// The kind of entry an `st_mode` describes.
pub fn kind_of_mode(mode: u32) -> EntryKind {
    match mode & 0o170_000 {
        MODE_FILE => EntryKind::File,
        MODE_DIR => EntryKind::Dir,
        MODE_LINK => EntryKind::Symlink,
        _ => EntryKind::Other,
    }
}

/// Maps an `io::Error` to a structured error.
pub fn io_error(e: &io::Error, what: &str) -> FcError {
    use io::ErrorKind as K;
    if is_link_refused(e) {
        return FcError::new(ErrorCode::PolicyDenied, "symbolic link is not followed");
    }
    let code = match e.kind() {
        K::NotFound => ErrorCode::NotFound,
        K::NotADirectory => ErrorCode::NotADirectory,
        K::PermissionDenied => ErrorCode::PermissionDenied,
        K::AlreadyExists => ErrorCode::AlreadyExists,
        K::StorageFull | K::QuotaExceeded => ErrorCode::NoSpace,
        K::InvalidInput | K::InvalidFilename => ErrorCode::InvalidParams,
        K::CrossesDevices => ErrorCode::CrossDevice,
        K::IsADirectory => return FcError::new(ErrorCode::InvalidParams, "not a regular file (directories are not opened as content)"),
        _ => ErrorCode::Io,
    };
    FcError::new(code, format!("{what}: {e}"))
}

fn wide(name: &RawPath) -> Result<Vec<u16>, FcError> {
    winpath::decode(single_name(name)?).map_err(|_| FcError::new(ErrorCode::InvalidParams, "not a single entry name"))
}

/// Antivirus and indexing open new files for a moment without sharing them. Such a refusal is
/// tried again for about half a second, then it is the answer.
fn patiently<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    let mut wait = Duration::from_millis(5);
    loop {
        match f() {
            Err(e) if matches!(e.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION)) && wait < Duration::from_millis(300) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            done => return done,
        }
    }
}

fn parent_of(path: &Path) -> Result<(DirHandle, RawPath), FcError> {
    let absolute = std::path::absolute(path).map_err(|e| io_error(&e, "path"))?;
    let (parent, name) = split_parent(&path_to_raw(&absolute)).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the root has no entry"))?;
    Ok((DirHandle::open(&parent)?, name))
}

/// Opens a regular file for reading without following a final link, with its stamp.
pub fn open_file_nofollow(path: &Path) -> Result<(std::fs::File, FileStamp), FcError> {
    let (dir, name) = parent_of(path)?;
    dir.open_file_stamped(&name)
}

/// Opens a regular file for reading as the user navigates (links are followed).
pub fn open_file_follow(path: &Path) -> Result<(std::fs::File, FileStamp), FcError> {
    // Resolved first: what is opened then is checked like any other entry.
    open_file_nofollow(&path.canonicalize().map_err(|e| io_error(&e, "open file"))?)
}

/// Opens the existing regular file `path` for a direct overwrite (FC-FS-09) and truncates it, but
/// only if it is still the file that was examined.
pub fn open_existing_for_overwrite(path: &Path, expected: FileIdentity) -> Result<std::fs::File, FcError> {
    let (dir, name) = parent_of(path)?;
    dir.open_for_overwrite(&name, expected)
}

/// The identity of an open file, as [`FileStamp`] has it.
pub fn file_identity(file: &std::fs::File) -> Result<FileIdentity, FcError> {
    filecraft_winfs::identity(file.as_handle()).map(identity_of).map_err(|e| io_error(&e, "file number"))
}

/// The stamp of a path, of a link itself.
pub fn lstat_stamp(path: &Path) -> Result<FileStamp, FcError> {
    let (dir, name) = parent_of(path)?;
    dir.stamp(&name)?.ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry"))
}

/// Renames without ever replacing an existing target.
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), FcError> {
    let ((from, name), (to, to_name)) = (parent_of(from)?, parent_of(to)?);
    from.rename(&name, &to, &to_name, false)
}

/// Renames over an existing target atomically.
pub fn rename_replace(from: &Path, to: &Path) -> Result<(), FcError> {
    let ((from, name), (to, to_name)) = (parent_of(from)?, parent_of(to)?);
    from.rename(&name, &to, &to_name, true)
}

/// Bytes available to this user on the volume holding `path`.
pub fn free_bytes(path: &Path) -> Result<u64, FcError> {
    DirHandle::open(&path_to_raw(path)).or_else(|_| parent_of(path).map(|(d, _)| d))?.free_bytes()
}

/// Free (for this user) and total bytes of the volume `path` is on.
pub fn fs_space(path: &RawPath) -> Result<(u64, u64), FcError> {
    DirHandle::open(path)?.fs_space()
}

/// Windows has no such number; only the XDG trash asks, which is not used here.
pub fn current_uid() -> u32 {
    0
}

/// Whether a process of this ID runs (one of another user counts).
pub fn process_exists(pid: u32) -> bool {
    filecraft_winfs::system::process_runs(pid)
}

/// An open directory: see the Unix one. Every operation goes through handles and single names.
#[derive(Debug)]
pub struct DirHandle {
    /// `None`: `/`, the directory of all drives.
    dir: Option<Dir>,
}

impl DirHandle {
    /// Opens an absolute directory path for interactive navigation (links in the path are
    /// followed, as the user navigates them).
    pub fn open(path: &RawPath) -> Result<DirHandle, FcError> {
        require_absolute(path)?;
        if path.as_bytes().iter().all(|b| *b == b'/') {
            return Ok(DirHandle { dir: None });
        }
        Dir::open(path.as_bytes()).map(|d| DirHandle { dir: Some(d) }).map_err(|e| io_error(&e, "open directory"))
    }

    pub fn confine(self, _: Arc<Confinement>) -> Result<DirHandle, FcError> {
        Confinement::snapshot().map(|_| self)
    }

    pub fn is_confined(&self) -> bool {
        false
    }

    /// The directory for an operation that `/` does not have.
    fn dir(&self) -> Result<&Dir, FcError> {
        self.dir.as_ref().ok_or_else(|| FcError::new(ErrorCode::PermissionDenied, "this is the list of drives, not a directory"))
    }

    pub fn try_clone(&self) -> Result<DirHandle, FcError> {
        let dir = self.dir.as_ref().map(Dir::try_clone).transpose().map_err(|e| io_error(&e, "duplicate handle"))?;
        Ok(DirHandle { dir })
    }

    /// Volume and number of the open directory (identity pinning, ADDON Access Policy FC-AP-03).
    pub fn identity(&self) -> Result<FileIdentity, FcError> {
        match &self.dir {
            Some(d) => d.info().map(|i| identity_of(i.identity)).map_err(|e| io_error(&e, "directory number")),
            None => Ok(FileIdentity { dev: 0, ino: 0 }),
        }
    }

    /// Opens the child directory `name` (one component) without following a link, a junction or
    /// a mounted volume (`PolicyDenied`).
    pub fn open_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        let Some(dir) = &self.dir else {
            single_name(name)?;
            return DirHandle::open(&RawPath::from_bytes([b"/", name.as_bytes()].concat()));
        };
        dir.open_dir(&wide(name)?).map(|d| DirHandle { dir: Some(d) }).map_err(|e| io_error(&e, "open directory"))
    }

    /// Creates the child directory `name` and opens it; an existing directory of that name is
    /// opened instead (pending grants, FC-AP-03).
    pub fn create_dir_nofollow(&self, name: &RawPath) -> Result<DirHandle, FcError> {
        match self.create_dir(name, 0o777) {
            Err(e) if e.code != ErrorCode::AlreadyExists => Err(e),
            _ => self.open_dir_nofollow(name),
        }
    }

    /// Creates the child directory `name`; never replaces anything. Rights are inherited from
    /// this directory, `mode` has no counterpart.
    pub fn create_dir(&self, name: &RawPath, _mode: u32) -> Result<(), FcError> {
        self.dir()?.create_dir(&wide(name)?).map_err(|e| io_error(&e, "create directory"))
    }

    /// Opens a regular file of this directory for reading; a link is never followed.
    pub fn open_file(&self, name: &RawPath) -> Result<std::fs::File, FcError> {
        self.open_file_stamped(name).map(|(f, _)| f)
    }

    /// [`DirHandle::open_file`] with the file's stamp (for "did it change?" checks).
    pub fn open_file_stamped(&self, name: &RawPath) -> Result<(std::fs::File, FileStamp), FcError> {
        let (dir, name) = (self.dir()?, wide(name)?);
        patiently(|| dir.open_file(&name)).map(|(f, i)| (f, stamp_of(&i))).map_err(|e| io_error(&e, "open file"))
    }

    /// Creates the new regular file `name` exclusively. Rights are inherited, `mode` has no
    /// counterpart.
    pub fn create_file(&self, name: &RawPath, _mode: u32) -> Result<std::fs::File, FcError> {
        self.dir()?.create_file(&wide(name)?).map_err(|e| io_error(&e, "create file"))
    }

    /// The same as [`DirHandle::create_file`], which reads here too.
    pub fn create_file_rw(&self, name: &RawPath, mode: u32) -> Result<std::fs::File, FcError> {
        self.create_file(name, mode)
    }

    /// Opens the regular file `name` for appending, creating it when missing (append-only
    /// journals).
    pub fn open_append(&self, name: &RawPath, _mode: u32) -> Result<std::fs::File, FcError> {
        self.dir()?.open_append(&wide(name)?).map_err(|e| io_error(&e, "open for append"))
    }

    /// Opens the existing regular file `name` for a direct overwrite (FC-FS-09) and truncates it,
    /// only if it is still the file that was examined.
    pub fn open_for_overwrite(&self, name: &RawPath, expected: FileIdentity) -> Result<std::fs::File, FcError> {
        let stale = || FcError::new(ErrorCode::StaleGeneration, "the target was replaced after it was checked; not overwritten");
        let (dir, name) = (self.dir()?, wide(name)?);
        let now = dir.entry(&name).map_err(|e| io_error(&e, "open target"))?;
        let examined = now.map(|i| i.identity).filter(|i| identity_of(*i) == expected).ok_or_else(stale)?;
        patiently(|| dir.open_for_overwrite(&name, examined)).map_err(|e| io_error(&e, "open target"))?.ok_or_else(stale)
    }

    /// The entry `name` of this directory (a link is not followed).
    pub fn entry(&self, name: &RawPath) -> Result<Entry, FcError> {
        if self.dir.is_none() {
            let found = self.list()?.into_iter().find(|e| e.name == *name);
            return found.ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such drive"));
        }
        let info = self.dir()?.entry(&wide(name)?).map_err(|e| io_error(&e, "read entry"))?;
        info.map(|i| entry_of(name.clone(), &i)).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry"))
    }

    /// The stamp of entry `name`; `None` when there is no such entry.
    pub fn stamp(&self, name: &RawPath) -> Result<Option<FileStamp>, FcError> {
        if self.dir.is_none() {
            return match self.open_dir_nofollow(name) {
                Ok(d) => d.dir()?.info().map(|i| Some(stamp_of(&i))).map_err(|e| io_error(&e, "read entry")),
                Err(e) if e.code == ErrorCode::NotFound => Ok(None),
                Err(e) => Err(e),
            };
        }
        self.dir()?.entry(&wide(name)?).map(|i| i.as_ref().map(stamp_of)).map_err(|e| io_error(&e, "read entry"))
    }

    /// Removes the non-directory entry `name` (a link itself, never its target).
    pub fn unlink(&self, name: &RawPath) -> Result<(), FcError> {
        let (dir, name) = (self.dir()?, wide(name)?);
        patiently(|| dir.unlink(&name)).map_err(|e| io_error(&e, "remove"))
    }

    /// Removes the directory `name` when it is empty; `false` when it is not.
    pub fn remove_empty_dir(&self, name: &RawPath) -> Result<bool, FcError> {
        let (dir, name) = (self.dir()?, wide(name)?);
        patiently(|| dir.remove_empty_dir(&name)).map_err(|e| io_error(&e, "remove directory"))
    }

    /// Renames entry `name` to `to_name` in directory `to`. Without `replace` an existing target
    /// is never replaced; with it, it is replaced in one atomic step.
    pub fn rename(&self, name: &RawPath, to: &DirHandle, to_name: &RawPath, replace: bool) -> Result<(), FcError> {
        let (dir, name, to, to_name) = (self.dir()?, wide(name)?, to.dir()?, wide(to_name)?);
        patiently(|| dir.rename(&name, to, &to_name, replace)).map_err(|e| io_error(&e, "rename"))
    }

    /// Gives the file `name` the second name `to_name` in `to`; an existing one is
    /// `AlreadyExists` (no-clobber publish).
    pub fn link(&self, name: &RawPath, to: &DirHandle, to_name: &RawPath) -> Result<(), FcError> {
        let (dir, name, to, to_name) = (self.dir()?, wide(name)?, to.dir()?, wide(to_name)?);
        patiently(|| dir.link(&name, to, &to_name)).map_err(|e| io_error(&e, "link"))
    }

    /// Links need a privilege on Windows that ordinary users do not have.
    pub fn symlink(&self, _target: &RawPath, _name: &RawPath) -> Result<(), FcError> {
        Err(FcError::new(ErrorCode::UnsupportedContext, "symbolic links are not created on Windows"))
    }

    /// Where the link `name` leads.
    pub fn read_link(&self, name: &RawPath) -> Result<RawPath, FcError> {
        let target = self.dir()?.read_link(&wide(name)?).map_err(|e| io_error(&e, "read link"))?;
        Ok(path_to_raw(Path::new(&OsString::from_wide(&target))))
    }

    /// Flushes the directory's entries to storage (after a rename or link).
    pub fn sync(&self) -> Result<(), FcError> {
        self.dir()?.sync().map_err(|e| io_error(&e, "flush directory"))
    }

    /// Whether this process may create entries in this directory. A pre-check only: the operation
    /// itself decides.
    pub fn can_change_entries(&self) -> bool {
        self.dir.as_ref().is_some_and(Dir::can_add_entries)
    }

    /// Bytes available to this user on this directory's volume.
    pub fn free_bytes(&self) -> Result<u64, FcError> {
        self.fs_space().map(|(free, _)| free)
    }

    /// Available and total bytes of this directory's volume (for free-space reserves).
    pub fn fs_space(&self) -> Result<(u64, u64), FcError> {
        self.dir()?.space().map_err(|e| io_error(&e, "free space"))
    }

    /// What entry `name` occupies: max(size, allocated) (quotas).
    pub fn allocated(&self, name: &RawPath) -> Result<u64, FcError> {
        let info = self.dir()?.entry(&wide(name)?).map_err(|e| io_error(&e, "read entry"))?;
        info.map(|i| i.size.max(i.allocated)).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry"))
    }

    /// Sets this directory's own modification time (after copying into it); `mode` has no
    /// counterpart.
    pub fn set_mode_and_mtime(&self, _mode: u32, mtime_ns: Option<i128>) -> Result<(), FcError> {
        match mtime_ns {
            Some(ns) => self.dir()?.set_modified(ns).map_err(|e| io_error(&e, "set time")),
            None => Ok(()),
        }
    }

    /// Lists in batches of at most `batch` entries; `sink` returns `false` to stop early
    /// (cancellation). `/` lists the drives, without asking them for anything.
    pub fn list_batches(&self, batch: usize, mut sink: impl FnMut(Vec<Entry>) -> bool) -> Result<(), FcError> {
        let entries: Vec<Entry> = match &self.dir {
            Some(d) => {
                let all = d.list().map_err(|e| io_error(&e, "read directory"))?;
                all.into_iter().map(|e| entry_of(RawPath::from_bytes(winpath::encode(&e.name)), &e.info)).collect()
            }
            None => crate::mounts()
                .into_iter()
                .map(|m| Entry {
                    name: RawPath::from_bytes(m.source.into_bytes()),
                    kind: EntryKind::Dir,
                    size: Field::Unknown,
                    modified_ns: Field::Unknown,
                    mode: Field::Unknown,
                    identity: None,
                })
                .collect(),
        };
        let mut entries = entries.into_iter().peekable();
        while entries.peek().is_some() {
            if !sink(entries.by_ref().take(batch.max(1)).collect()) {
                return Ok(());
            }
        }
        Ok(())
    }
}

/// Opens the log for appending, never through a link somebody put there. Private because the
/// user's own directories are.
pub(crate) fn open_log(path: &Path) -> io::Result<std::fs::File> {
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = std::fs::OpenOptions::new().append(true).create(true).custom_flags(OPEN_REPARSE_POINT).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::ErrorKind::PermissionDenied.into()) }
}

/// Makes `dir` and what is missing above it. In the user's profile, where FileCraft keeps its
/// files, new directories are the user's only.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// A program that runs apart from ours: no console window, and Ctrl+C in ours does not reach it.
pub(crate) fn detach(c: &mut std::process::Command) {
    const NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const NO_WINDOW: u32 = 0x0800_0000;
    std::os::windows::process::CommandExt::creation_flags(c, NEW_PROCESS_GROUP | NO_WINDOW);
}

/// The program `p`, also without its extension. Scripts (`.bat`, `.cmd`) are left out: `cmd` would
/// read their arguments once more, by its own rules.
pub(crate) fn runnable(p: PathBuf) -> Option<PathBuf> {
    let is_program = |p: &Path| p.extension().is_some_and(|e| ["exe", "com"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    if is_program(&p) && p.is_file() {
        return Some(p);
    }
    ["exe", "com"].iter().find_map(|ext| {
        let mut full = p.clone().into_os_string();
        full.push(".");
        full.push(ext);
        // `symlink_metadata`: the store's programs are links of a kind `metadata` cannot follow.
        std::fs::symlink_metadata(&full).is_ok_and(|m| !m.is_dir()).then(|| full.into())
    })
}

/// Whether two paths lead to the same directory (links resolved).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let id = |p: &Path| DirHandle::open(&path_to_raw(p)).and_then(|d| d.identity()).ok();
    a == b || id(a).is_some_and(|x| id(b) == Some(x))
}
