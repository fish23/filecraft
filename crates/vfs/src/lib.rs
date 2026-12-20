//! Virtual filesystem (SPEC §5): one interface over local directories, archives (FC.05,
//! [`archive`]), the session's sandbox (FC.08, `filecraft-sandbox`) and Git mounts (§17.4). Reads are confined to
//! the access policy of a restricted session when set.

pub mod archive;
mod git;
mod stop;

pub use git::git_error;
pub use stop::{Stop, stoppable};

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub use archive::write::{Choice, PackFormat, WriteReport, ZipEdit, pack, pack_in, pack_locations, zip_edit, zip_edit_in};
pub use archive::{ArchiveFormat, ArchiveLimits, archive_format};
use archive::{Index, Item, Locator};
use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, Location, RawPath};
use filecraft_platform::{DirChain, DirHandle};

/// Cancellation and progress of an extraction.
pub trait ExtractCtl {
    fn cancelled(&self) -> bool;
    /// Bytes written so far by this extraction.
    fn progress(&mut self, bytes: u64);
}

#[derive(Debug, Default)]
pub struct ExtractReport {
    pub files: u64,
    pub bytes: u64,
    /// Entries not extracted (archive path) and why.
    pub failed: Vec<(RawPath, FcError)>,
    pub cancelled: bool,
}

/// A local directory opened through a [`ReadScope`]: real, or a synthetic ancestor that only
/// leads to grants (its listing shows just those names, without metadata).
pub enum ScopedDir {
    Real(DirHandle),
    Synthetic(Vec<RawPath>),
}

/// Read confinement of a restricted session (ADDON Access Policy, D-31), implemented by the
/// engine: every local directory and file is opened beneath the session root without following
/// symlinks, and only where the policy allows reading.
pub trait ReadScope: Send + Sync {
    fn open_dir(&self, path: &RawPath) -> Result<ScopedDir, FcError>;
    /// A regular file, readable by the policy, opened without following symlinks.
    fn open_file(&self, path: &RawPath) -> Result<File, FcError>;
    /// `lstat` of an entry (synthetic for an ancestor that only leads to grants).
    fn stat(&self, path: &RawPath) -> Result<Entry, FcError>;
}

fn synthetic_entry(name: RawPath) -> Entry {
    Entry { name, kind: EntryKind::Dir, size: Field::Unknown, modified_ns: Field::Unknown, mode: Field::Unknown, identity: None }
}

/// Identity of an archive's bytes: a local file's (dev, inode, size, mtime), or an entry of one.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    Local(u64, u64, u64, i128),
    Nested(Box<Key>, Vec<u8>),
}

const CACHED_INDEXES: usize = 8;

/// An archive's bytes, its index and a normalized path inside it (`""` = root).
type ArchiveItem = (Arc<File>, Arc<Index>, Vec<u8>);

#[derive(Default)]
struct Cache {
    /// Most recently used last.
    indexes: Vec<(Key, Arc<Index>)>,
    spools: Vec<(Key, Arc<File>, u64)>,
    spool_bytes: u64,
}

pub struct Vfs {
    /// Restricted session (ADDON Access Policy): every local read goes through it. `None`:
    /// unrestricted, as the user navigates. (One access validator, review P4.)
    scope: Option<Arc<dyn ReadScope>>,
    limits: ArchiveLimits,
    /// The nesting depth can change at run time (a setting, D-30).
    max_depth: std::sync::atomic::AtomicUsize,
    spool_dir: Option<PathBuf>,
    cache: Mutex<Cache>,
    /// The session's sandbox (FC-SB-01): `Location::Sandbox` of its ID is served from it.
    sandbox: Option<Arc<filecraft_sandbox::Shared>>,
    /// The sandbox under review (FC.10): a read-only snapshot served to the owner's panels.
    review: Mutex<Option<Arc<filecraft_sandbox::Shared>>>,
    /// Git mounts (SPEC §17.4): `Location::Git` of a registered mount is served from it.
    git: Mutex<HashMap<filecraft_model::GitMountId, Arc<filecraft_git::Mount>>>,
}

static SPOOL_SEQ: AtomicU64 = AtomicU64::new(0);

/// Local reads in a sandbox session: none (FC-SB-09, the panels show only the sandbox).
pub struct NoLocal;

impl ReadScope for NoLocal {
    fn open_dir(&self, _: &RawPath) -> Result<ScopedDir, FcError> {
        Err(outside_sandbox())
    }
    fn open_file(&self, _: &RawPath) -> Result<File, FcError> {
        Err(outside_sandbox())
    }
    fn stat(&self, _: &RawPath) -> Result<Entry, FcError> {
        Err(outside_sandbox())
    }
}

pub fn outside_sandbox() -> FcError {
    FcError::new(ErrorCode::PolicyDenied, "outside the sandbox: a sandbox session reaches nothing else")
}

fn vpath(rel: &RawPath) -> Result<filecraft_sandbox::VPath, FcError> {
    filecraft_sandbox::VPath::from_rel(rel)
}

impl Vfs {
    pub fn unrestricted() -> Vfs {
        Vfs {
            scope: None,
            limits: ArchiveLimits::default(),
            max_depth: std::sync::atomic::AtomicUsize::new(ArchiveLimits::default().max_depth),
            spool_dir: None,
            cache: Mutex::default(),
            sandbox: None,
            review: Mutex::new(None),
            git: Mutex::default(),
        }
    }

    /// Confines every local read to `scope` (restricted session).
    pub fn scoped(scope: Arc<dyn ReadScope>) -> Vfs {
        Vfs { scope: Some(scope), ..Vfs::unrestricted() }
    }

    /// Serves `Location::Sandbox` of this sandbox; any other sandbox is refused.
    pub fn with_sandbox(mut self, sandbox: Arc<filecraft_sandbox::Shared>) -> Vfs {
        self.sandbox = Some(sandbox);
        self
    }

    pub fn with_archive_limits(mut self, limits: ArchiveLimits) -> Vfs {
        self.limits = limits;
        self.max_depth = std::sync::atomic::AtomicUsize::new(limits.max_depth);
        self
    }

    /// Changes the archive nesting depth (clamped to 1..=10).
    pub fn set_max_depth(&self, depth: usize) {
        self.max_depth.store(depth.clamp(1, ArchiveLimits::MAX_DEPTH_SETTING), Ordering::Relaxed);
    }

    /// Where nested archives are spooled (default `$XDG_CACHE_HOME/filecraft/spool`).
    pub fn with_spool_dir(mut self, dir: PathBuf) -> Vfs {
        self.spool_dir = Some(dir);
        self
    }

    pub fn archive_limits(&self) -> &ArchiveLimits {
        &self.limits
    }

    /// The session's sandbox when `id` is it; `PolicyDenied` otherwise.
    fn sandbox(&self, id: &filecraft_model::SandboxId) -> Result<Arc<filecraft_sandbox::Shared>, FcError> {
        match &self.sandbox {
            Some(s) if s.id() == *id => return Ok(s.clone()),
            _ => {}
        }
        match self.review.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            Some(s) if s.id() == *id => Ok(s.clone()),
            _ => Err(FcError::new(ErrorCode::PolicyDenied, "not the sandbox of this session")),
        }
    }

    /// Serves `Location::Sandbox` of the sandbox under review (a read-only snapshot), or none.
    pub fn set_review(&self, snapshot: Option<Arc<filecraft_sandbox::Shared>>) {
        *self.review.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
    }

    /// Opens a sandbox file for reading.
    fn sandbox_file(&self, id: &filecraft_model::SandboxId, rel: &RawPath) -> Result<File, FcError> {
        let p = vpath(rel)?;
        self.sandbox(id)?.with(|s| s.open_read(&p))
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open_dir(&self, path: &RawPath) -> Result<DirHandle, FcError> {
        if let Some(scope) = &self.scope {
            return match scope.open_dir(path)? {
                ScopedDir::Real(h) => Ok(h),
                ScopedDir::Synthetic(_) => Err(FcError::new(ErrorCode::PolicyDenied, "only navigation is allowed here")),
            };
        }
        DirHandle::open(path)
    }

    /// Opens a local file for reading: through the session's scope (restricted) or as the user
    /// navigates (symlinks followed); a FIFO, socket or device is refused at once (review B1).
    fn open_local_file(&self, path: &RawPath) -> Result<File, FcError> {
        if let Some(scope) = &self.scope {
            return scope.open_file(path);
        }
        // fs-audit: allow (unrestricted read as the user navigates)
        filecraft_platform::open_file_follow(&filecraft_platform::raw_to_path(path)).map(|(f, _)| f)
    }

    /// Lists a directory location.
    pub fn list(&self, loc: &Location) -> Result<Vec<Entry>, FcError> {
        match loc {
            Location::Local(path) => match &self.scope {
                Some(scope) => match scope.open_dir(path)? {
                    ScopedDir::Real(h) => h.list(),
                    ScopedDir::Synthetic(names) => Ok(names.into_iter().map(synthetic_entry).collect()),
                },
                None => self.open_dir(path)?.list(),
            },
            Location::Archive { container, entry } => {
                let (_, _, index) = self.index(container)?;
                let dir = archive::dir_path(entry.as_bytes())?;
                Ok(index.children(&dir)?.into_iter().map(entry_of).collect())
            }
            Location::Sandbox { id, rel } => {
                let p = vpath(rel)?;
                self.sandbox(id)?.with(|s| s.list(&p))
            }
            Location::Git(_) => self.git_list(loc),
        }
    }

    /// Lists in batches (progressive listing, FC-PNL-05); `sink` returns `false` to cancel.
    pub fn list_batches(&self, loc: &Location, batch: usize, mut sink: impl FnMut(Vec<Entry>) -> bool) -> Result<(), FcError> {
        match loc {
            Location::Local(path) if self.scope.is_none() => self.open_dir(path)?.list_batches(batch, sink),
            Location::Local(path) => match self.scope.as_ref().map(|s| s.open_dir(path)).transpose()? {
                Some(ScopedDir::Real(h)) => h.list_batches(batch, sink),
                _ => {
                    let all = self.list(loc)?;
                    sink(all);
                    Ok(())
                }
            },
            _ => {
                let all = self.list(loc)?;
                let mut it = all.into_iter().peekable();
                while it.peek().is_some() {
                    if !sink(it.by_ref().take(batch).collect()) {
                        break;
                    }
                }
                Ok(())
            }
        }
    }

    /// Metadata of one entry (FC-FILE-03): local with `lstat` semantics, or inside an archive.
    pub fn stat(&self, loc: &Location) -> Result<Entry, FcError> {
        match loc {
            Location::Local(path) => {
                if let Some(scope) = &self.scope {
                    return scope.stat(path);
                }
                let (dir, name) =
                    filecraft_platform::split_parent(path).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the root has no entry"))?;
                self.open_dir(&dir)?.entry(&name)
            }
            Location::Archive { container, .. } => {
                let (_, index, path) = self.archive_item(loc)?;
                match index.get(&path) {
                    Some(item) => Ok(entry_of(item)),
                    None => {
                        // The archive root: described as a directory named after the archive.
                        let name = match container.as_ref() {
                            Location::Local(p) => filecraft_platform::split_parent(p).map(|(_, n)| n),
                            Location::Archive { entry, .. } => {
                                entry.as_bytes().rsplit(|&b| b == b'/').next().map(|n| RawPath::from_bytes(n.to_vec()))
                            }
                            Location::Sandbox { rel, .. } => rel.as_bytes().rsplit(|&b| b == b'/').next().map(|n| RawPath::from_bytes(n.to_vec())),
                            Location::Git(_) => None,
                        }
                        .unwrap_or_else(|| RawPath::from_bytes(b"/".to_vec()));
                        Ok(Entry {
                            name,
                            kind: EntryKind::Dir,
                            size: Field::Unknown,
                            modified_ns: Field::Unknown,
                            mode: Field::Unknown,
                            identity: None,
                        })
                    }
                }
            }
            Location::Sandbox { id, rel } => {
                let p = vpath(rel)?;
                self.sandbox(id)?.with(|s| s.stat(&p))
            }
            Location::Git(_) => self.git_stat(loc),
        }
    }

    /// The child location for an entry name of a directory location.
    pub fn child(&self, loc: &Location, name: &RawPath) -> Result<Location, FcError> {
        match loc {
            Location::Local(path) => Ok(Location::Local(filecraft_platform::join(path, name)?)),
            Location::Archive { container, entry } => {
                let n = name.as_bytes();
                if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
                    return Err(FcError::new(ErrorCode::InvalidParams, "invalid entry name"));
                }
                let mut p = vec![b'/'];
                p.extend(archive::dir_path(entry.as_bytes())?);
                if p.len() > 1 {
                    p.push(b'/');
                }
                p.extend_from_slice(n);
                Ok(Location::Archive { container: container.clone(), entry: RawPath::from_bytes(p) })
            }
            Location::Sandbox { id, rel } => Ok(Location::Sandbox { id: *id, rel: vpath(rel)?.join(name.as_bytes())?.to_rel() }),
            Location::Git(_) => Self::git_child(loc, name),
        }
    }

    /// The parent location and the name of `loc` inside it; `None` at the top. The parent of an
    /// archive root is the directory (or archive directory) holding the archive file.
    pub fn parent(&self, loc: &Location) -> Option<(Location, RawPath)> {
        match loc {
            Location::Local(path) => filecraft_platform::split_parent(path).map(|(p, n)| (Location::Local(p), n)),
            Location::Archive { container, entry } => {
                let dir = archive::dir_path(entry.as_bytes()).ok()?;
                if dir.is_empty() {
                    return self.parent(container);
                }
                let (up, name) = match dir.iter().rposition(|&b| b == b'/') {
                    Some(i) => ([b"/", &dir[..i]].concat(), dir[i + 1..].to_vec()),
                    None => (b"/".to_vec(), dir.clone()),
                };
                Some((Location::Archive { container: container.clone(), entry: RawPath::from_bytes(up) }, RawPath::from_bytes(name)))
            }
            Location::Sandbox { id, rel } => {
                let p = vpath(rel).ok()?;
                let (parent, name) = p.split()?;
                Some((Location::Sandbox { id: *id, rel: parent.to_rel() }, RawPath::from_bytes(name.to_vec())))
            }
            Location::Git(_) => Self::git_parent(loc),
        }
    }

    // --- archives ---------------------------------------------------------------------------

    /// The bytes of an archive file at `loc` (local, or an entry of another archive spooled).
    fn container_file(&self, loc: &Location) -> Result<(Arc<File>, Key), FcError> {
        match loc {
            Location::Local(path) => {
                let f = self.open_local_file(path)?;
                let m = f.metadata().map_err(|e| filecraft_platform::io_error(&e, "stat archive"))?;
                let key = Key::Local(m.dev(), m.ino(), m.size(), i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()));
                Ok((Arc::new(f), key))
            }
            Location::Archive { container, entry } => {
                let (outer, okey, index) = self.index(container)?;
                let path = archive::normalize(entry.as_bytes()).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry"))?;
                let item = index.get(&path).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry in the archive"))?;
                let key = Key::Nested(Box::new(okey), path.clone());
                {
                    let mut c = self.cache();
                    if let Some(i) = c.spools.iter().position(|(k, ..)| *k == key) {
                        let hit = c.spools.remove(i);
                        let file = hit.1.clone();
                        c.spools.push(hit);
                        return Ok((file, key));
                    }
                }
                let max = self.limits.max_entry_bytes.min(self.limits.max_temp_bytes);
                if item.size > max {
                    return Err(FcError::new(ErrorCode::LimitExceeded, format!("nested archive larger than {max} bytes")));
                }
                let mut spool = self.spool_file()?;
                archive::read_item(&outer, item, &self.limits, max, Some(self.limits.max_total_bytes), &mut |r| {
                    std::io::copy(r, &mut spool).map(|_| ()).map_err(|e| archive::io_to_fc(&e, "spool nested archive"))
                })?;
                let size = spool.metadata().map_err(|e| filecraft_platform::io_error(&e, "stat spool"))?.len();
                let file = Arc::new(spool);
                let mut c = self.cache();
                while c.spool_bytes + size > self.limits.max_temp_bytes && !c.spools.is_empty() {
                    let (_, _, s) = c.spools.remove(0);
                    c.spool_bytes -= s;
                }
                c.spool_bytes += size;
                c.spools.push((key.clone(), file.clone(), size));
                Ok((file, key))
            }
            Location::Sandbox { id, rel } => {
                let f = self.sandbox_file(id, rel)?;
                let m = f.metadata().map_err(|e| filecraft_platform::io_error(&e, "stat archive"))?;
                let key = Key::Local(m.dev(), m.ino(), m.size(), i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()));
                Ok((Arc::new(f), key))
            }
            Location::Git(_) => Err(FcError::new(ErrorCode::Unsupported, "archives inside a Git mount: copy them out first (F5)")),
        }
    }

    /// A new spool file, already unlinked: it disappears with the last handle, even on a crash.
    fn spool_file(&self) -> Result<File, FcError> {
        let dir = match &self.spool_dir {
            Some(d) => d.clone(),
            None => std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                .ok_or_else(|| FcError::new(ErrorCode::NotFound, "no cache directory (XDG_CACHE_HOME/HOME)"))?
                .join("filecraft/spool"),
        };
        // fs-audit: allow (spool: internal cache service)
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| filecraft_platform::io_error(&e, "create spool directory"))?;
        let name = format!(".spool-{}-{}", std::process::id(), SPOOL_SEQ.fetch_add(1, Ordering::Relaxed));
        let path = dir.join(name);
        // fs-audit: allow (spool: internal cache service)
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| filecraft_platform::io_error(&e, "create spool file"))?;
        // fs-audit: allow (spool: internal cache service)
        std::fs::remove_file(&path).map_err(|e| filecraft_platform::io_error(&e, "unlink spool file"))?;
        Ok(f)
    }

    /// The (cached) index of the archive file at `container`.
    fn index(&self, container: &Location) -> Result<(Arc<File>, Key, Arc<Index>), FcError> {
        let depth = container.archive_depth() + 1;
        let max = self.max_depth.load(Ordering::Relaxed);
        if depth > max {
            return Err(FcError::new(ErrorCode::LimitExceeded, format!("archives nested deeper than {max} levels")));
        }
        let (file, key) = self.container_file(container)?;
        {
            let mut c = self.cache();
            if let Some(i) = c.indexes.iter().position(|(k, _)| *k == key) {
                let hit = c.indexes.remove(i);
                let index = hit.1.clone();
                c.indexes.push(hit);
                return Ok((file, key, index));
            }
        }
        let index = Arc::new(archive::build_index(&file, &self.limits)?);
        let mut c = self.cache();
        if c.indexes.len() >= CACHED_INDEXES {
            c.indexes.remove(0);
        }
        c.indexes.push((key.clone(), index.clone()));
        Ok((file, key, index))
    }

    fn archive_item(&self, loc: &Location) -> Result<ArchiveItem, FcError> {
        match loc {
            Location::Archive { container, entry } => {
                let (file, _, index) = self.index(container)?;
                let path = archive::dir_path(entry.as_bytes())?;
                if !path.is_empty() && index.get(&path).is_none() {
                    return Err(FcError::new(ErrorCode::NotFound, "no such entry in the archive"));
                }
                Ok((file, index, path))
            }
            _ => Err(FcError::new(ErrorCode::InvalidParams, "not an archive location")),
        }
    }

    /// Reads a file (local or in an archive) through `f`, at most `max` bytes for archive
    /// entries (also bounded by the per-entry limit).
    pub fn with_reader<T>(&self, loc: &Location, max: u64, f: &mut dyn FnMut(&mut dyn Read) -> Result<T, FcError>) -> Result<T, FcError> {
        match loc {
            Location::Local(path) => {
                let mut file = self.open_local_file(path)?;
                f(&mut file)
            }
            Location::Archive { .. } => {
                let (file, index, path) = self.archive_item(loc)?;
                let item = index.get(&path).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the archive root is not a file"))?;
                let max = max.min(self.limits.max_entry_bytes);
                archive::read_item(&file, item, &self.limits, max, Some(self.limits.max_total_bytes), f)
            }
            Location::Sandbox { id, rel } => {
                let mut file = self.sandbox_file(id, rel)?;
                f(&mut file)
            }
            Location::Git(_) => self.git_read(loc, f),
        }
    }

    /// Up to `len` bytes of a file from `offset` (FC-VWR-01 windows), and whether that reached
    /// its end. A local file seeks; an archive entry is read through up to `offset` (its data is
    /// a stream), still in bounded memory.
    pub fn read_at(&self, loc: &Location, offset: u64, len: u64) -> Result<(Vec<u8>, bool), FcError> {
        let io = |e: std::io::Error| archive::io_to_fc(&e, "read");
        let take = |r: &mut dyn Read| -> Result<(Vec<u8>, bool), FcError> {
            let mut buf = Vec::new();
            Read::take(r, len + 1).read_to_end(&mut buf).map_err(io)?;
            let eof = buf.len() as u64 <= len;
            buf.truncate(usize::try_from(len).unwrap_or(usize::MAX));
            Ok((buf, eof))
        };
        match loc {
            Location::Local(path) => {
                let mut file = self.open_local_file(path)?;
                std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset)).map_err(io)?;
                take(&mut file)
            }
            Location::Sandbox { id, rel } => {
                let mut file = self.sandbox_file(id, rel)?;
                std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset)).map_err(io)?;
                take(&mut file)
            }
            _ => self.with_reader(loc, u64::MAX, &mut |r| {
                let skipped = std::io::copy(&mut Read::take(&mut *r, offset), &mut std::io::sink()).map_err(io)?;
                if skipped < offset {
                    return Ok((Vec::new(), true));
                }
                take(r)
            }),
        }
    }

    /// Extracts an archive entry into the directory at `dest_dir` (opened as the user navigates;
    /// see [`Vfs::extract_into`]).
    pub fn extract(&self, loc: &Location, dest_dir: &Path, ctl: &mut dyn ExtractCtl) -> Result<ExtractReport, FcError> {
        let dir = DirHandle::open(&filecraft_platform::path_to_raw(dest_dir))?;
        self.extract_into(loc, &Arc::new(dir), ctl)
    }

    /// Extracts an archive entry (file or directory with everything below it, or the whole
    /// archive for its root) into the directory `dest`, which should be new and private (a
    /// staging directory). Through handles only (review P1): directories are created and opened
    /// one component at a time without following symlinks, files are created exclusively,
    /// symlinks only at the end, and nothing below a symlink or special entry of the archive is
    /// written (FC-VFS-03).
    pub fn extract_into(&self, loc: &Location, dest: &Arc<DirHandle>, ctl: &mut dyn ExtractCtl) -> Result<ExtractReport, FcError> {
        if matches!(loc, Location::Git(_)) {
            return self.git_extract(loc, dest, ctl);
        }
        let (file, index, path) = self.archive_item(loc)?;
        let items: Vec<&Item> = if path.is_empty() { index.items.iter().collect() } else { index.subtree(&path) };
        let base_len = if path.is_empty() { 0 } else { path.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1) };
        let needed: u64 = items.iter().filter(|i| i.kind == EntryKind::File).map(|i| i.size).sum();
        let free = dest.free_bytes()?;
        if needed > free {
            return Err(FcError::new(ErrorCode::InsufficientSpace, format!("extracting needs {needed} bytes, {free} free")));
        }
        let mut report = ExtractReport::default();
        // Components of an item below `dest` (its own name last).
        let comps = |i: &Item| -> Vec<RawPath> {
            i.path[base_len..].split(|&b| b == b'/').filter(|c| !c.is_empty()).map(|c| RawPath::from_bytes(c.to_vec())).collect()
        };
        let refuse = |report: &mut ExtractReport, i: &Item, e: FcError| report.failed.push((RawPath::from_bytes(i.path.clone()), e));
        let mut chain = DirChain::new(dest.clone());
        let mut files: Vec<&Item> = Vec::new();
        let mut links: Vec<&Item> = Vec::new();
        for &i in &items {
            if index.through_non_dir(&i.path) {
                refuse(&mut report, i, FcError::new(ErrorCode::PermissionDenied, "below a symlink or special entry of the archive; not extracted"));
                continue;
            }
            match i.kind {
                EntryKind::Dir => {
                    chain.at(&comps(i), true)?;
                }
                EntryKind::File => files.push(i),
                EntryKind::Symlink => links.push(i),
                EntryKind::Other => refuse(&mut report, i, FcError::new(ErrorCode::InvalidParams, "hard links and special files are not extracted")),
            }
        }
        let mut written = 0u64;
        let mut write_one =
            |i: &Item, r: &mut dyn Read, report: &mut ExtractReport, ctl: &mut dyn ExtractCtl, chain: &mut DirChain| -> Result<(), FcError> {
                let c = comps(i);
                let Some((name, parent)) = c.split_last() else { return Err(FcError::new(ErrorCode::InvalidParams, "empty entry name")) };
                let dir = chain.at(parent, true)?;
                let mode = i.mode.map_or(0o644, |m| (m & 0o755) | 0o600);
                let mut out = dir.create_file(name, mode)?;
                let ours = out.metadata().ok().map(|m| (m.dev(), m.ino()));
                let remove_ours = |dir: &DirHandle| {
                    if let (Some(ours), Ok(Some(now))) = (ours, dir.stamp(name))
                        && (now.dev, now.ino) == ours
                    {
                        let _ = dir.unlink(name);
                    }
                };
                let mut buf = vec![0u8; 256 << 10];
                loop {
                    if ctl.cancelled() {
                        drop(out);
                        remove_ours(&dir);
                        report.cancelled = true;
                        return Ok(());
                    }
                    let n = match r.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            drop(out);
                            remove_ours(&dir);
                            return Err(archive::io_to_fc(&e, "read archive"));
                        }
                    };
                    if let Err(e) = out.write_all(&buf[..n]) {
                        // Never a file cut short under its real name: the caller moves what is here.
                        drop(out);
                        remove_ours(&dir);
                        return Err(filecraft_platform::io_error(&e, "write file"));
                    }
                    written += n as u64;
                    ctl.progress(written);
                }
                if let Err(e) = out.sync_all() {
                    drop(out);
                    remove_ours(&dir);
                    return Err(filecraft_platform::io_error(&e, "fsync"));
                }
                if let Some(ns) = i.mtime_ns.and_then(|ns| u64::try_from(ns).ok()) {
                    let _ = out.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(ns));
                }
                report.files += 1;
                report.bytes += i.size;
                Ok(())
            };
        if index.format == ArchiveFormat::TarGz {
            let wanted: HashMap<u64, usize> =
                files.iter().enumerate().filter_map(|(slot, i)| if let Locator::TarGz(o) = i.loc { Some((o, slot)) } else { None }).collect();
            let mut failures = Vec::new();
            archive::tar_gz_each(&file, &self.limits, &wanted, &mut |slot, r| {
                if report.cancelled {
                    return Err(FcError::new(ErrorCode::InvalidTransition, "cancelled"));
                }
                if let Err(e) = write_one(files[slot], r, &mut report, ctl, &mut chain) {
                    failures.push((RawPath::from_bytes(files[slot].path.clone()), e));
                }
                Ok(())
            })
            .or_else(|e| if report.cancelled { Ok(()) } else { Err(e) })?;
            report.failed.extend(failures);
        } else {
            for i in &files {
                if report.cancelled {
                    break;
                }
                let r = archive::read_item(&file, i, &self.limits, u64::MAX, None, &mut |r| write_one(i, r, &mut report, ctl, &mut chain));
                if let Err(e) = r {
                    refuse(&mut report, i, e);
                }
            }
        }
        if !report.cancelled {
            for i in links {
                let Some(t) = &i.link else { continue };
                let c = comps(i);
                let Some((name, parent)) = c.split_last() else { continue };
                let r = chain.at(parent, true).and_then(|dir| dir.symlink(&RawPath::from_bytes(t.clone()), name));
                if let Err(e) = r {
                    refuse(&mut report, i, e);
                }
            }
        }
        Ok(report)
    }
}

fn entry_of(i: &Item) -> Entry {
    Entry {
        name: RawPath::from_bytes(i.name().to_vec()),
        kind: i.kind,
        size: if i.kind == EntryKind::Dir { Field::Unknown } else { Field::Known(i.size) },
        modified_ns: i.mtime_ns.map_or(Field::Unknown, Field::Known),
        mode: i.mode.map_or(Field::Unknown, Field::Known),
        identity: None,
    }
}
