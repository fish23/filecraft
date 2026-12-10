//! How an operation reaches the filesystem (review P1, D-32). Every operation resolves the few
//! directories it was given (sources' parents, destination) through a [`Scope`] **when it runs**,
//! not when it is submitted, and below them works only with handles and single entry names.
//! Unrestricted sessions use [`HostScope`] (paths as the user navigates them); a restricted
//! session's scope (the engine's access policy) opens beneath the pinned root, confined, and
//! checks the permission for each request. One code path for both.

use filecraft_model::{ErrorCode, FcError, RawPath};

use crate::DirHandle;

/// What an operation does with a directory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    /// Reads its entries (copy/pack source, extraction source container).
    Read,
    /// Creates entries in it (destination). A pending write grant on the way is materialised.
    Write,
    /// Like `Write`, and missing directories on the way are created where writing is allowed
    /// (the trash).
    Create,
}

/// What an operation does with one entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryNeed {
    /// Reads it (copy/pack source).
    Read,
    /// Moves, renames or removes it.
    Change,
    /// Creates it (a new name).
    New,
}

pub trait Scope: Send + Sync {
    /// The directory at `path`, opened for `need`.
    fn dir(&self, path: &RawPath, need: Need) -> Result<DirHandle, FcError>;

    /// The parent directory of the entry at `path`, opened for `need`, and the entry's name.
    fn entry(&self, path: &RawPath, need: EntryNeed) -> Result<(DirHandle, RawPath), FcError>;

    /// A restricted session: operations create no symbolic links (ADDON Access Policy §4).
    fn restricted(&self) -> bool {
        false
    }
}

/// The unrestricted session: paths are opened as the user navigates them (symlinks in the
/// given paths followed); below them, operations still never follow a symlink.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostScope;

impl Scope for HostScope {
    fn dir(&self, path: &RawPath, need: Need) -> Result<DirHandle, FcError> {
        if need == Need::Create {
            // fs-audit: allow (HostScope: unrestricted session, paths as the user gives them)
            std::fs::create_dir_all(crate::raw_to_path(path)).map_err(|e| crate::io_error(&e, "create directory"))?;
        }
        DirHandle::open(path)
    }

    fn entry(&self, path: &RawPath, _need: EntryNeed) -> Result<(DirHandle, RawPath), FcError> {
        let (parent, name) = crate::split_parent(path).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the root has no entry"))?;
        Ok((DirHandle::open(&parent)?, name))
    }
}

/// The directories along one path below a base handle, opened one component at a time without
/// following symlinks and kept while consecutive requests share a prefix (a pre-order walk opens
/// each directory once and holds at most its depth in descriptors).
pub struct DirChain {
    base: std::sync::Arc<DirHandle>,
    comps: Vec<RawPath>,
    dirs: Vec<std::sync::Arc<DirHandle>>,
}

impl DirChain {
    pub fn new(base: std::sync::Arc<DirHandle>) -> DirChain {
        DirChain { base, comps: Vec::new(), dirs: Vec::new() }
    }

    pub fn base(&self) -> &std::sync::Arc<DirHandle> {
        &self.base
    }

    /// The directory at `comps` below the base. With `create`, missing directories are created
    /// (mode `0o755`, umask applies); an existing entry that is not a directory (a symlink
    /// included) is an error, never followed.
    pub fn at(&mut self, comps: &[RawPath], create: bool) -> Result<std::sync::Arc<DirHandle>, FcError> {
        let common = self.comps.iter().zip(comps).take_while(|(a, b)| a == b).count();
        self.comps.truncate(common);
        self.dirs.truncate(common);
        for c in &comps[common..] {
            let parent = self.dirs.last().unwrap_or(&self.base).clone();
            let next = match parent.open_dir_nofollow(c) {
                Ok(h) => h,
                Err(e) if create && e.code == ErrorCode::NotFound => {
                    match parent.create_dir(c, 0o755) {
                        Ok(()) => {}
                        Err(e) if e.code == ErrorCode::AlreadyExists => {}
                        Err(e) => return Err(e),
                    }
                    parent.open_dir_nofollow(c)?
                }
                Err(e) => return Err(e),
            };
            self.comps.push(c.clone());
            self.dirs.push(std::sync::Arc::new(next));
        }
        Ok(self.dirs.last().unwrap_or(&self.base).clone())
    }
}
