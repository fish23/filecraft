//! What the three launchers share (D-17: `filecraft`, `filecraft-cli`, `filecraft-mcp`): the XDG
//! directories, the access gate (ADDON FC-AP-01) and opening the sandbox of a sandbox session
//! (§5a.8). Only trusted launchers call this, with their own argv; nothing here reads a request.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_model::{ErrorCode, FcError, RawPath, SandboxId};

use crate::access::{Access, AccessArgs, AccessPolicy, LaunchKind};

fn xdg(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
        .map(|p| p.join("filecraft"))
}

/// `$XDG_STATE_HOME/filecraft`: journal, session, sandboxes.
pub fn state_dir() -> Option<PathBuf> {
    xdg("XDG_STATE_HOME", ".local/state")
}

/// The local log of all three programs, `$XDG_STATE_HOME/filecraft/log` (FC-SET-03).
pub fn log() -> Option<Arc<filecraft_platform::log::Log>> {
    let dir = state_dir()?.join("log");
    Some(Arc::new(filecraft_platform::log::Log::new(&dir, Some(filecraft_platform::log::Level::Info))))
}

/// `$XDG_CACHE_HOME/filecraft` (D-30 b): private copies and the spool of nested archives.
pub fn cache_dir() -> Option<PathBuf> {
    xdg("XDG_CACHE_HOME", ".cache")
}

/// `$XDG_CONFIG_HOME/filecraft`: settings, bookmarks, associations.
pub fn config_dir() -> Option<PathBuf> {
    xdg("XDG_CONFIG_HOME", ".config")
}

/// Creates `dir` (mode 0700) and returns it, or `None` when it cannot be created.
pub fn private_dir(dir: PathBuf) -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    // fs-audit: allow (launcher start-up: the app's own XDG directories, before any session)
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok().map(|()| dir)
}

/// A size: bytes, or with `K`/`M`/`G`/`T` (`KiB`… alike, powers of 1024).
pub fn parse_size(s: &str) -> Option<u64> {
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (n, unit) = s.split_at(digits);
    let n: u64 = n.parse().ok()?;
    let shift = match unit {
        "" | "B" => 0,
        "K" | "KiB" => 10,
        "M" | "MiB" => 20,
        "G" | "GiB" => 30,
        "T" | "TiB" => 40,
        _ => return None,
    };
    n.checked_mul(1u64 << shift)
}

/// The access flags first (ADDON §1): any error before anything else starts. Returns the policy
/// (`None` = standard mode) and the remaining arguments in order.
pub fn access_gate(argv: Vec<OsString>, cwd: &Path, kind: LaunchKind) -> Result<(Option<AccessPolicy>, Vec<OsString>), FcError> {
    let (access, rest) = AccessArgs::extract(argv)?;
    let policy = AccessPolicy::resolve(&access, cwd, kind)?;
    Ok((policy, rest))
}

/// SandboxFS launch (§5a.8, D-17): create a sandbox over a directory, or continue one.
#[derive(Clone, Debug, PartialEq)]
pub enum SandboxArg {
    Create { base: PathBuf, quota: u64, label: Option<String> },
    Open { id: SandboxId },
}

/// With an explicit root, the base of a sandbox must lie in its readable area (AT-FC-AP-05B: the
/// permissions are the intersection; a sandbox never widens the root).
fn base_within(policy: Option<&AccessPolicy>, base: &Path) -> Result<(), FcError> {
    let Some(policy) = policy else { return Ok(()) };
    // fs-audit: allow (start-up check of the launch argument; the store pins the base by identity)
    let real = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let raw = RawPath::from_bytes(real.as_os_str().as_encoded_bytes().to_vec());
    match policy.virtual_of(&raw) {
        Some(v) if policy.allows(Access::Read, &v) => Ok(()),
        _ => Err(FcError::new(ErrorCode::PolicyDenied, format!("the sandbox base {} is outside the readable area of the root", base.display()))),
    }
}

/// An opened sandbox and whether this launch created it.
pub struct OpenedSandbox {
    pub shared: Arc<filecraft_sandbox::Shared>,
    pub created: bool,
}

/// Opens the sandbox of a sandbox session before anything else starts: a new one over a
/// directory, or an existing one to continue; the one writer (§5a.3).
pub fn open_sandbox(arg: &SandboxArg, cwd: &Path, policy: Option<&AccessPolicy>) -> Result<OpenedSandbox, FcError> {
    let dir = filecraft_sandbox::Store::default_dir()
        .ok_or_else(|| FcError::new(ErrorCode::UnsupportedContext, "no state directory for sandboxes (XDG_STATE_HOME/HOME)"))?;
    let store = filecraft_sandbox::Store::open(&dir)?;
    let (sb, created) = match arg {
        SandboxArg::Create { base, quota, label } => {
            let base = if base.is_absolute() { base.clone() } else { cwd.join(base) };
            base_within(policy, &base)?;
            let raw = RawPath::from_bytes(base.as_os_str().as_encoded_bytes().to_vec());
            (store.create(&raw, &filecraft_sandbox::CreateOptions { quota: *quota, label: label.clone() })?, true)
        }
        SandboxArg::Open { id } => {
            let base = store.info(*id)?.base;
            base_within(policy, Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(base.as_bytes())))?;
            (store.open_sandbox(*id, filecraft_sandbox::Mode::Write)?, false)
        }
    };
    Ok(OpenedSandbox { shared: filecraft_sandbox::Shared::new(sb), created })
}
