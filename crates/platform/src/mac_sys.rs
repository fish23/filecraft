//! macOS counterpart of `linux_sys.rs`. There is no `openat2` and no mount ID, so a confinement
//! cannot be created: restricted sessions refuse to start (fail closed) until they have an
//! implementation of their own (docs/PORT-WIN-MAC.md, R7).

use std::ffi::OsString;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use filecraft_model::{ErrorCode, FcError};
use objc2_foundation::{NSFileManager, NSString, NSURL};
use rustix::fs::{RawMode, Stat};
use rustix::io::Errno;

use crate::Capabilities;

pub fn capabilities() -> Capabilities {
    Capabilities {
        fd_relative_open: true,
        resolve_beneath: false,
        posix_mode: true,
        symlinks: true,
        // APFS and HFS+ volumes are case-insensitive unless formatted otherwise.
        case_sensitive: false,
        system_trash: true,
    }
}

/// The same value as `std::os::unix::fs::MetadataExt::dev` (which extends the sign).
pub(crate) fn dev_of(st: &Stat) -> u64 {
    i64::from(st.st_dev).cast_unsigned()
}

pub(crate) fn mode_of(st: &Stat) -> u32 {
    u32::from(st.st_mode)
}

pub(crate) fn raw_mode(mode: u32) -> RawMode {
    // File type and permission bits both fit in 16 bits.
    RawMode::try_from(mode & 0xffff).unwrap_or(0)
}

/// `fsync` leaves data in the drive's cache on macOS; `F_FULLFSYNC` does not. Filesystems without
/// it (network, FAT) get the plain call.
pub(crate) fn sync_dir(fd: impl AsFd) -> Result<(), Errno> {
    let fd = fd.as_fd();
    rustix::fs::fcntl_fullfsync(fd).or_else(|_| rustix::fs::fsync(fd))
}

fn unsupported() -> FcError {
    FcError::new(ErrorCode::UnsupportedContext, "restricted sessions are not available on macOS yet; refusing (fail closed)")
}

/// Never created here: see the module's description.
#[derive(Debug)]
pub struct Confinement(());

impl Confinement {
    pub fn snapshot() -> Result<Confinement, FcError> {
        Err(unsupported())
    }

    pub(crate) fn check(&self, _: impl AsFd) -> Result<(), FcError> {
        Err(unsupported())
    }

    pub(crate) fn open_dir(&self, _: impl AsFd, _: &[u8]) -> Result<OwnedFd, FcError> {
        Err(unsupported())
    }
}

/// This program.
pub fn self_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "filecraft".into())
}

/// The system's opener for documents (FC-OPEN-02).
pub fn system_opener() -> Vec<OsString> {
    vec!["/usr/bin/open".into()]
}

/// Windows can be opened unless the user came over SSH.
pub fn graphical_session() -> bool {
    std::env::var_os("SSH_CONNECTION").is_none()
}

/// Why there is no graphical session.
pub const NO_GRAPHICAL_SESSION: &str = "logged in over SSH";

/// Terminal.app in `dir`.
pub fn system_terminal(dir: &Path) -> Vec<OsString> {
    vec!["/usr/bin/open".into(), "-a".into(), "Terminal".into(), dir.as_os_str().to_owned()]
}

/// Moves `path` to the Trash as Finder does, so it can be put back from there. The system takes
/// a path, not a handle: only for sessions without restrictions. A name that is not UTF-8 is
/// refused, never guessed.
pub fn system_trash(path: &Path) -> Result<(), FcError> {
    let fail = |m: String| FcError::new(ErrorCode::TrashUnavailable, m);
    let text = std::str::from_utf8(path.as_os_str().as_bytes()).map_err(|_| fail("the Trash takes only names in UTF-8".into()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(text));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| fail(format!("cannot move to the Trash: {}", e.localizedDescription())))
}
