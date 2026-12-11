//! SandboxFS (SPEC §5a, FC-SB-01–10): a persistent copy-on-write workspace over a base
//! directory. RED scaffold: the API only; every operation is unimplemented.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use filecraft_model::{Entry, ErrorCode, FcError, RawPath, SandboxId};

fn unimplemented() -> FcError {
    FcError::new(ErrorCode::Unimplemented, "SandboxFS: RED scaffold")
}

/// Test-only crash point (`FILECRAFT_CRASH_AT=<point>` aborts the process there).
pub fn fault(point: &str) {
    #[cfg(feature = "fault-injection")]
    if std::env::var("FILECRAFT_CRASH_AT").is_ok_and(|p| p == point) {
        std::process::abort();
    }
    let _ = point;
}

/// Default quota (D-18) and its minimum (§5a.5).
pub const DEFAULT_QUOTA: u64 = 2 << 30;
pub const MIN_QUOTA: u64 = 64 << 20;

/// A path inside a sandbox, relative to its root (`""` = the root).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct VPath(Vec<u8>);

impl VPath {
    pub fn root() -> VPath {
        VPath(Vec::new())
    }

    pub fn parse(bytes: &[u8]) -> Result<VPath, FcError> {
        Ok(VPath(bytes.to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Active,
    Closed,
    Review,
    Committing,
    Committed,
    Discarded,
    RecoveryRequired,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Write,
    Read,
}

#[derive(Clone, Debug)]
pub struct CreateOptions {
    pub quota: u64,
    pub label: Option<String>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        CreateOptions { quota: DEFAULT_QUOTA, label: None }
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub id: SandboxId,
    pub label: Option<String>,
    pub base: RawPath,
    pub state: State,
    pub generation: u64,
    pub quota: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct WriteOptions {
    pub mode: u32,
    pub mtime_ns: Option<i128>,
    pub replace: bool,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions { mode: 0o644, mtime_ns: None, replace: false }
    }
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store, FcError> {
        Ok(Store { path: dir.to_path_buf() })
    }

    pub fn default_dir() -> Option<PathBuf> {
        None
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn create(&self, _base: &RawPath, _opts: &CreateOptions) -> Result<Sandbox, FcError> {
        Err(unimplemented())
    }

    pub fn open_sandbox(&self, _id: SandboxId, _mode: Mode) -> Result<Sandbox, FcError> {
        Err(unimplemented())
    }

    pub fn info(&self, _id: SandboxId) -> Result<Info, FcError> {
        Err(unimplemented())
    }

    pub fn list(&self) -> Result<Vec<Info>, FcError> {
        Err(unimplemented())
    }
}

pub struct Sandbox {
    info: Info,
}

impl Sandbox {
    pub fn id(&self) -> SandboxId {
        self.info.id
    }

    pub fn info(&self) -> Info {
        self.info.clone()
    }

    pub fn generation(&self) -> u64 {
        self.info.generation
    }

    pub fn list(&self, _dir: &VPath) -> Result<Vec<Entry>, FcError> {
        Err(unimplemented())
    }

    pub fn stat(&self, _path: &VPath) -> Result<Entry, FcError> {
        Err(unimplemented())
    }

    pub fn open_read(&self, _path: &VPath) -> Result<File, FcError> {
        Err(unimplemented())
    }

    pub fn write_file(&mut self, _path: &VPath, _data: &mut dyn Read, _opts: &WriteOptions) -> Result<(), FcError> {
        Err(unimplemented())
    }

    pub fn create_dir(&mut self, _path: &VPath) -> Result<(), FcError> {
        Err(unimplemented())
    }

    pub fn remove(&mut self, _path: &VPath) -> Result<(), FcError> {
        Err(unimplemented())
    }

    pub fn rename(&mut self, _from: &VPath, _to: &VPath) -> Result<(), FcError> {
        Err(unimplemented())
    }

    pub fn close(self) -> Result<(), FcError> {
        Err(unimplemented())
    }
}
