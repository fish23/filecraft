//! Virtual filesystem (SPEC §5): one interface over local directories now, archives (FC.05)
//! and SandboxFS (FC.08) later. Reads are confined to automation roots when they are set.

use filecraft_model::{Entry, ErrorCode, FcError, Location, RawPath};
use filecraft_platform::{DirHandle, Root};

pub struct Vfs {
    /// `None`: interactive, unrestricted. `Some`: reads only beneath these roots (FC-SEC-01).
    read_roots: Option<Vec<Root>>,
}

impl Vfs {
    pub fn unrestricted() -> Vfs {
        Vfs { read_roots: None }
    }

    pub fn rooted(roots: Vec<Root>) -> Vfs {
        Vfs { read_roots: Some(roots) }
    }

    fn open_dir(&self, path: &RawPath) -> Result<DirHandle, FcError> {
        match &self.read_roots {
            None => DirHandle::open(path),
            Some(roots) => {
                let root = roots.iter().find(|r| r.relative(path).is_ok());
                let root = root.ok_or_else(|| FcError::new(ErrorCode::OutsideRoot, "outside every read root"))?;
                root.open_dir(path)
            }
        }
    }

    /// Lists a directory location.
    pub fn list(&self, loc: &Location) -> Result<Vec<Entry>, FcError> {
        match loc {
            Location::Local(path) => self.open_dir(path)?.list(),
            Location::Archive { .. } => Err(FcError::new(ErrorCode::Unimplemented, "archive VFS arrives in FC.05")),
            Location::Sandbox { .. } => Err(FcError::new(ErrorCode::Unimplemented, "SandboxFS arrives in FC.08")),
        }
    }

    /// Lists in batches (progressive listing, FC-PNL-05); `sink` returns `false` to cancel.
    pub fn list_batches(&self, loc: &Location, batch: usize, sink: impl FnMut(Vec<Entry>) -> bool) -> Result<(), FcError> {
        match loc {
            Location::Local(path) => self.open_dir(path)?.list_batches(batch, sink),
            _ => self.list(loc).map(|_| ()),
        }
    }

    /// The child location for an entry name of a directory location.
    pub fn child(&self, loc: &Location, name: &RawPath) -> Result<Location, FcError> {
        match loc {
            Location::Local(path) => Ok(Location::Local(filecraft_platform::join(path, name)?)),
            _ => Err(FcError::new(ErrorCode::Unimplemented, "only local locations in this stage")),
        }
    }

    /// The parent location and the name of `loc` inside it; `None` at the top.
    pub fn parent(&self, loc: &Location) -> Option<(Location, RawPath)> {
        match loc {
            Location::Local(path) => filecraft_platform::split_parent(path).map(|(p, n)| (Location::Local(p), n)),
            _ => None,
        }
    }
}
