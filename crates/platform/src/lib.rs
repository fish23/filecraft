//! Platform capabilities and backends (SPEC §1.3, FC-ARC-07). This crate and the hosts'
//! bootstrap are the only places with `cfg(target_os)`; everything above talks to the
//! capability-described API here.

mod caps;
pub mod launch;
pub mod log;
pub mod scope;
mod tz;
/// Options for a file only its owner may read (where the system has such a mode).
pub fn private_file_options() -> std::fs::OpenOptions {
    #[allow(unused_mut)]
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

pub use caps::Capabilities;
pub use launch::{Launch, find_program, run_foreground, same_dir, spawn_detached};
pub use scope::{DirChain, EntryNeed, HostScope, Need, Scope};
pub use tz::{PosixTz, TimeZone, civil};

#[cfg(target_os = "linux")]
mod linux_mounts;
#[cfg(target_os = "macos")]
mod mac_mounts;
#[cfg(target_os = "linux")]
#[path = "linux_sys.rs"]
mod sys;
#[cfg(target_os = "macos")]
#[path = "mac_sys.rs"]
mod sys;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod unix_tz;
#[cfg(unix)]
mod unix_wake;
#[cfg(target_os = "linux")]
#[path = "linux_watch.rs"]
mod watch;
#[cfg(target_os = "macos")]
#[path = "mac_watch.rs"]
mod watch;

#[cfg(target_os = "linux")]
pub use linux_mounts::{mounts, parse_mounts};
#[cfg(target_os = "macos")]
pub use mac_mounts::mounts;
pub use sys::{Confinement, NO_GRAPHICAL_SESSION, capabilities, graphical_session, self_exe, system_opener, system_terminal, system_trash};
#[cfg(unix)]
pub use unix::{
    DirHandle, FileStamp, current_uid, free_bytes, fs_space, io_error, is_hidden, join, kind_of_mode, lstat_stamp, open_existing_for_overwrite,
    open_file_follow, open_file_nofollow, path_to_raw, process_exists, raw_to_path, rename_noreplace, rename_replace, split_parent,
};
#[cfg(unix)]
pub use unix_tz::{local_time_zone, zone_from};
#[cfg(unix)]
pub use unix_wake::WakePipe;
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "fault-injection"))]
pub use watch::set_watch_delay_for_tests;
pub use watch::{WatchEvent, WatchId, Watcher};

/// A mounted filesystem a person would go to (FC-UX-02).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mount {
    pub path: filecraft_model::RawPath,
    pub filesystem: String,
    /// The device or the remote address.
    pub source: String,
    pub read_only: bool,
    /// Asking it for its space could hang when the other side is gone.
    pub remote: bool,
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("filecraft-platform: only Linux and macOS have a backend; Windows is TODO (SPEC D-10, docs/PORT-WIN-MAC.md)");
