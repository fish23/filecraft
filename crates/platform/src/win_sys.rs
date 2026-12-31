//! Windows counterpart of `linux_sys.rs`. Restricted sessions refuse to start (fail closed) until
//! they have an implementation of their own (docs/PORT-WIN-MAC.md, R7).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use filecraft_model::{ErrorCode, FcError, RawPath};
use filecraft_winfs::system;

use crate::{Capabilities, Mount, TimeZone};

pub fn capabilities() -> Capabilities {
    Capabilities { fd_relative_open: true, resolve_beneath: false, posix_mode: false, symlinks: true, case_sensitive: false, system_trash: true }
}

/// Never created here: see the module's description.
#[derive(Debug)]
pub struct Confinement(());

impl Confinement {
    pub fn snapshot() -> Result<Confinement, FcError> {
        Err(FcError::new(ErrorCode::UnsupportedContext, "restricted sessions are not available on Windows yet; refusing (fail closed)"))
    }
}

/// This program.
pub fn self_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "filecraft.exe".into())
}

/// Explorer opens a document in the program Windows has for it (FC-OPEN-02). It takes one path
/// and no command line of a shell.
pub fn system_opener() -> Vec<OsString> {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    vec![windows.join("explorer.exe").into_os_string()]
}

/// Windows can always be opened.
pub fn graphical_session() -> bool {
    true
}

/// Why there is no graphical session.
pub const NO_GRAPHICAL_SESSION: &str = "no desktop";

/// Windows Terminal when it is installed, else the classic console, in `dir`.
pub fn system_terminal(dir: &Path) -> Vec<OsString> {
    if let Some(wt) = crate::find_program("wt") {
        return vec![wt.into_os_string(), "-d".into(), dir.as_os_str().to_owned()];
    }
    crate::find_program("conhost").map(|c| vec![c.into_os_string(), "powershell.exe".into()]).unwrap_or_default()
}

/// Not yet: the system's calls delete some files for good instead (too big, a drive without a
/// bin), and that must never happen silently (FC-FS-06).
pub fn system_trash(_: &Path) -> Result<(), FcError> {
    Err(FcError::new(ErrorCode::TrashUnavailable, "the Recycle Bin is not available in this version yet; Shift+F8 deletes permanently"))
}

/// The drives.
pub fn mounts() -> Vec<Mount> {
    system::drives()
        .into_iter()
        .map(|d| Mount {
            path: RawPath::from_bytes(format!("/{}:", d.letter).into_bytes()),
            filesystem: d.filesystem,
            source: format!("{}:", d.letter),
            read_only: d.read_only,
            remote: d.remote,
        })
        .collect()
}

/// `TZ` with a POSIX rule when it is set, else the zone of Windows, else UTC.
pub fn local_time_zone() -> TimeZone {
    let own = std::env::var("TZ").ok().and_then(|t| TimeZone::from_posix(&t));
    own.or_else(|| TimeZone::from_posix(&system::posix_time_zone()?)).unwrap_or_default()
}

/// Windows cannot wait for the console and a pipe at once this way: the caller waits its own way.
pub struct WakePipe(());

impl WakePipe {
    pub fn new() -> std::io::Result<WakePipe> {
        Ok(WakePipe(()))
    }

    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }

    pub fn wait(&self, _: Duration) -> bool {
        false
    }
}
