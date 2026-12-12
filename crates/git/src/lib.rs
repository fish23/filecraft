//! Read-only Git mounts over the system `git` (SPEC §17.2, §17.4; D-36, D-37).
//!
//! - [`Git`] is the only place in FileCraft that starts `git`: an exact argv, never a shell, an
//!   empty environment apart from a fixed allow-list, configuration only from the command line
//!   (`-c`), an explicit `--git-dir` and a working directory outside every repository.
//! - [`RemoteUrl`] accepts SSH addresses only (G.0R); everything else is refused before git runs.
//! - [`SshConfig`] renders the generated OpenSSH configuration passed with `-F`.
//! - [`Mount`] is a bare partial clone (`--filter=blob:none`) used as a cache: refs, commit trees
//!   and streamed blobs; blobs arrive lazily through the same isolated invocation.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Stable error codes (structured errors at the boundary, like the rest of the catalog).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// The `git` program does not exist or cannot be started.
    GitNotFound,
    /// `git` is older than the supported minimum (2.32).
    GitTooOld,
    /// The address is not a valid SSH address.
    InvalidUrl,
    /// A transport other than SSH (HTTPS comes in G.0H; `file`, `ext::` and others never).
    UnsupportedTransport,
    /// A revision that is neither a known ref nor a hexadecimal object name.
    InvalidRevision,
    /// The revision, path or object does not exist.
    NotFound,
    /// The server's host key is not in `known_hosts`.
    HostKeyUnknown,
    /// The server's host key differs from the one in `known_hosts`.
    HostKeyChanged,
    /// The server refused the offered identities.
    AuthenticationRequired,
    /// Any other failure of `git` or `ssh`.
    Git,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        unimplemented!("G.0R step 1")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitError {
    pub code: ErrorCode,
    pub message: String,
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for GitError {}

pub type Result<T> = std::result::Result<T, GitError>;

/// An SSH address: `ssh://[user@]host[:port]/path` or the scp form `[user@]host:path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUrl {
    user: Option<String>,
    host: String,
    port: Option<u16>,
    path: String,
    scp: bool,
}

impl RemoteUrl {
    pub fn parse(_text: &str) -> Result<RemoteUrl> {
        unimplemented!("G.0R step 1")
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// The address as passed to git (the form the user gave, normalised).
    pub fn to_git_arg(&self) -> String {
        unimplemented!("G.0R step 1")
    }
}

/// The generated OpenSSH configuration (SPEC §17.2, §17.4): passed with `-F`, so neither the
/// user's `~/.ssh/config` nor `/etc/ssh/ssh_config` is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshConfig {
    /// The `ssh` program (absolute path).
    pub program: PathBuf,
    /// The user's `known_hosts`, only read (`StrictHostKeyChecking yes`).
    pub known_hosts: PathBuf,
    /// The user's SSH agent socket; `None` = `IdentityAgent none` (anonymous or default keys).
    pub identity_agent: Option<PathBuf>,
}

impl SshConfig {
    /// The text of the configuration file.
    pub fn render(&self) -> Result<String> {
        unimplemented!("G.0R step 1")
    }
}

/// One planned start of `git`, exactly as it will be executed (no shell, `env_clear` + `env`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The complete environment of the process.
    pub env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
}

/// The system `git`, checked to be at least 2.32, with a private state directory (an empty
/// `HOME` and an empty working directory).
#[derive(Clone, Debug)]
pub struct Git {
    program: PathBuf,
    version: (u32, u32, u32),
    state: PathBuf,
}

impl Git {
    /// Runs `git --version` isolated; creates `state_dir/home` and `state_dir/work`.
    pub fn new(_program: &Path, _state_dir: &Path) -> Result<Git> {
        unimplemented!("G.0R step 1")
    }

    pub fn version(&self) -> (u32, u32, u32) {
        self.version
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn state_dir(&self) -> &Path {
        &self.state
    }

    /// The invocation of `git <args>` for the repository `git_dir` (if any), with the SSH
    /// configuration file `ssh_config` (if any).
    pub fn invocation(&self, _ssh_config: Option<&Path>, _git_dir: Option<&Path>, _args: &[OsString]) -> Invocation {
        unimplemented!("G.0R step 1")
    }
}

/// A hexadecimal object name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Oid(String);

impl Oid {
    /// A full object name: 40 (SHA-1) or 64 (SHA-256) hexadecimal digits, stored in lower case.
    pub fn parse(_hex: &str) -> Result<Oid> {
        unimplemented!("G.0R step 1")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    /// Full name, e.g. `refs/heads/main`.
    pub name: String,
    pub kind: RefKind,
    /// The commit (annotated tags are peeled).
    pub commit: Oid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refs {
    /// The remote's default branch (`refs/heads/…`), if it has one.
    pub head: Option<String>,
    pub list: Vec<Ref>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Executable,
    Symlink,
    Dir,
    Submodule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    /// The raw name (not necessarily UTF-8).
    pub name: Vec<u8>,
    pub kind: EntryKind,
    pub oid: Oid,
    /// Blob size; `None` for directories and submodules.
    pub size: Option<u64>,
}

/// A streamed blob (`git cat-file blob`); the process is reaped when the reader is dropped.
pub struct Blob {
    _private: (),
}

impl std::io::Read for Blob {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        unimplemented!("G.0R step 1")
    }
}

/// A Git mount's cache: a bare partial clone at `git_dir`; the generated SSH configuration sits
/// next to it (`<git_dir>.ssh_config`).
#[derive(Debug)]
pub struct Mount {
    git: Git,
    git_dir: PathBuf,
    ssh_config: PathBuf,
}

impl Mount {
    /// Clones `url` into `git_dir` (a missing directory) or, when the cache exists, fetches. A
    /// failed clone leaves no `git_dir` behind.
    pub fn open(_git: &Git, _ssh: &SshConfig, _url: &RemoteUrl, _git_dir: &Path) -> Result<Mount> {
        unimplemented!("G.0R step 1")
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Updates branches and tags from the server (`--prune`).
    pub fn fetch(&self) -> Result<()> {
        unimplemented!("G.0R step 1")
    }

    pub fn refs(&self) -> Result<Refs> {
        unimplemented!("G.0R step 1")
    }

    /// A branch or tag name (short or full) from [`Mount::refs`], or a hexadecimal object name
    /// (4–64 digits) of a commit; nothing else reaches git.
    pub fn resolve(&self, _revision: &str) -> Result<Oid> {
        unimplemented!("G.0R step 1")
    }

    /// The entries of the directory `path` (raw, `/`-separated, empty = root) in `commit`.
    pub fn tree(&self, _commit: &Oid, _path: &[u8]) -> Result<Vec<TreeEntry>> {
        unimplemented!("G.0R step 1")
    }

    /// Streams the blob `oid`; a missing blob is fetched lazily from the server.
    pub fn open_blob(&self, _oid: &Oid) -> Result<Blob> {
        unimplemented!("G.0R step 1")
    }
}
