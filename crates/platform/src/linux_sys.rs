//! What Linux does differently from other Unix systems: field types of `stat`, kernel-checked
//! resolution (`openat2`), mount IDs, places the desktop gives.

use std::ffi::OsString;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use filecraft_model::{ErrorCode, FcError};
use rustix::fs::{AtFlags, CWD, Mode, RawMode, ResolveFlags, Stat};
use rustix::io::Errno;

use crate::Capabilities;
use crate::backend::{DIR_FLAGS, errno_error, symlink_not_followed};

/// Probes `openat2` once; old kernels (< 5.6) or seccomp filters report ENOSYS/EPERM.
fn resolve_beneath_supported() -> bool {
    static PROBE: OnceLock<bool> = OnceLock::new();
    *PROBE.get_or_init(|| rustix::fs::openat2(CWD, ".", DIR_FLAGS, Mode::empty(), ResolveFlags::BENEATH).is_ok())
}

pub fn capabilities() -> Capabilities {
    Capabilities {
        fd_relative_open: true,
        resolve_beneath: resolve_beneath_supported(),
        posix_mode: true,
        symlinks: true,
        case_sensitive: true,
        system_trash: false,
    }
}

pub(crate) fn dev_of(st: &Stat) -> u64 {
    st.st_dev
}

pub(crate) fn mode_of(st: &Stat) -> u32 {
    st.st_mode
}

pub(crate) fn raw_mode(mode: u32) -> RawMode {
    mode
}

/// Flushes a directory's entries to storage.
pub(crate) fn sync_dir(fd: impl AsFd) -> Result<(), Errno> {
    rustix::fs::fsync(fd)
}

fn mount_id(fd: impl AsFd) -> Result<u64, FcError> {
    let st = rustix::fs::statx(fd, "", AtFlags::EMPTY_PATH, rustix::fs::StatxFlags::MNT_ID).map_err(|e| errno_error(e, "statx"))?;
    if st.stx_mask & rustix::fs::StatxFlags::MNT_ID.bits() == 0 {
        return Err(FcError::new(ErrorCode::UnsupportedContext, "mount IDs unavailable (Linux < 5.8); refusing (fail closed)"));
    }
    Ok(st.stx_mnt_id)
}

/// What confines a restricted session, carried by every directory handle opened from its root
/// (review P1, D-32): child directories are opened only with `openat2(RESOLVE_BENEATH |
/// RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS)`, and only on mounts that existed when the
/// session started (a mount that appears or is replaced later has a new mount ID and is
/// refused). Without `openat2` or mount IDs (`statx`, Linux ≥ 5.8) a confinement cannot be
/// created: fail closed.
#[derive(Debug)]
pub struct Confinement {
    mounts: std::collections::HashSet<u64>,
}

impl Confinement {
    /// Snapshot of the mounts existing now (`/proc/self/mountinfo`).
    pub fn snapshot() -> Result<Confinement, FcError> {
        if !resolve_beneath_supported() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "kernel-checked resolution (openat2) is unavailable; refusing (fail closed)"));
        }
        let text = std::fs::read_to_string("/proc/self/mountinfo")
            .map_err(|e| FcError::new(ErrorCode::UnsupportedContext, format!("mount table unavailable ({e}); refusing (fail closed)")))?;
        let mounts: std::collections::HashSet<u64> = text.lines().filter_map(|l| l.split(' ').next()?.parse().ok()).collect();
        if mounts.is_empty() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "empty mount table; refusing (fail closed)"));
        }
        Ok(Confinement { mounts })
    }

    pub(crate) fn check(&self, fd: impl AsFd) -> Result<(), FcError> {
        let id = mount_id(fd)?;
        if self.mounts.contains(&id) {
            Ok(())
        } else {
            Err(FcError::new(ErrorCode::PolicyDenied, "a filesystem mounted after the session started is not entered"))
        }
    }

    /// Opens the child directory `name` of `dir`, checked by the kernel and against the mounts.
    pub(crate) fn open_dir(&self, dir: impl AsFd, name: &[u8]) -> Result<OwnedFd, FcError> {
        if !resolve_beneath_supported() {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "kernel-checked resolution (openat2) is unavailable; refusing (fail closed)"));
        }
        let how = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
        let fd = match rustix::fs::openat2(dir, name, DIR_FLAGS, Mode::empty(), how) {
            Ok(fd) => fd,
            Err(Errno::LOOP) => return Err(symlink_not_followed()),
            Err(e) => return Err(errno_error(e, "open directory")),
        };
        self.check(&fd)?;
        Ok(fd)
    }
}

/// This program, also after its file was replaced by an update.
pub fn self_exe() -> PathBuf {
    "/proc/self/exe".into()
}

/// The desktop's opener for documents (FC-OPEN-02).
pub fn system_opener() -> Vec<OsString> {
    vec!["xdg-open".into()]
}

/// Whether a graphical session is reachable (X11 or Wayland).
pub fn graphical_session() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
}

/// Why there is no graphical session.
pub const NO_GRAPHICAL_SESSION: &str = "neither DISPLAY nor WAYLAND_DISPLAY is set";

/// The first known terminal on `PATH`, started in `dir`: those that keep one process for all
/// windows are told the directory.
pub fn system_terminal(dir: &Path) -> Vec<OsString> {
    const KNOWN: [&str; 9] = ["x-terminal-emulator", "xfce4-terminal", "gnome-terminal", "konsole", "kitty", "alacritty", "foot", "wezterm", "xterm"];
    let Some((name, path)) = KNOWN.iter().find_map(|n| crate::find_program(n).map(|p| (*n, p))) else { return Vec::new() };
    let mut argv = vec![path.into_os_string()];
    match name {
        "xfce4-terminal" | "gnome-terminal" => {
            let mut a = OsString::from("--working-directory=");
            a.push(dir.as_os_str());
            argv.push(a);
        }
        "konsole" => argv.extend([OsString::from("--workdir"), dir.as_os_str().to_owned()]),
        _ => {}
    }
    argv
}

/// Linux has no system call for the trash; `filecraft-ops` implements the XDG one.
pub fn system_trash(_: &Path) -> Result<(), FcError> {
    Err(FcError::new(ErrorCode::TrashUnavailable, "no system trash"))
}
