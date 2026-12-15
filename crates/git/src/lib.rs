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

pub mod cache;
mod mount;
mod run;
mod ssh;
mod url;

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
    /// The server's TLS certificate is not trusted (GIT-AUTH-07).
    CertificateInvalid,
    /// The server answered with a redirect, which is never followed (GIT-AUTH-05).
    RedirectRefused,
    /// Any other failure of `git` or `ssh`.
    Git,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::GitNotFound => "git_not_found",
            ErrorCode::GitTooOld => "git_too_old",
            ErrorCode::InvalidUrl => "invalid_url",
            ErrorCode::UnsupportedTransport => "unsupported_transport",
            ErrorCode::InvalidRevision => "invalid_revision",
            ErrorCode::NotFound => "not_found",
            ErrorCode::HostKeyUnknown => "host_key_unknown",
            ErrorCode::HostKeyChanged => "host_key_changed",
            ErrorCode::AuthenticationRequired => "authentication_required",
            ErrorCode::CertificateInvalid => "certificate_invalid",
            ErrorCode::RedirectRefused => "redirect_refused",
            ErrorCode::Git => "git",
        }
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

/// How a mount reaches its server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Ssh,
    Https,
}

/// Trust of an HTTPS mount (SPEC §17.4, D-38): the system CAs, or only the CA file the owner
/// named for this mount.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpsConfig {
    pub ca_file: Option<PathBuf>,
}

/// An SSH address (`ssh://[user@]host[:port]/path` or the scp form `[user@]host:path`) or an
/// anonymous HTTPS address (`https://host[:port]/path`, never with credentials).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUrl {
    user: Option<String>,
    host: String,
    port: Option<u16>,
    path: String,
    scp: bool,
    transport: Transport,
}

impl RemoteUrl {
    pub fn transport(&self) -> Transport {
        self.transport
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
    pub fn version(&self) -> (u32, u32, u32) {
        self.version
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn state_dir(&self) -> &Path {
        &self.state
    }
}

/// A hexadecimal object name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Oid(String);

impl Oid {
    /// A full object name: 40 (SHA-1) or 64 (SHA-256) hexadecimal digits, stored in lower case.
    pub fn parse(hex: &str) -> Result<Oid> {
        if (hex.len() == 40 || hex.len() == 64) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Oid(hex.to_ascii_lowercase()))
        } else {
            Err(GitError { code: ErrorCode::InvalidRevision, message: format!("not an object id: {hex:?}") })
        }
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

/// One commit of [`Mount::log`] (G.0R step 3b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitInfo {
    pub commit: Oid,
    /// Author time, seconds since 1970.
    pub time: u64,
    pub author: String,
    pub subject: String,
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
    stream: run::Stream,
}

impl std::io::Read for Blob {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stream.read(buf)
    }
}

/// A Git mount's cache: a bare partial clone at `git_dir`; the generated SSH configuration sits
/// next to it (`<git_dir>.ssh_config`).
#[derive(Debug)]
pub struct Mount {
    git: Git,
    git_dir: PathBuf,
    access: mount::Access,
}
