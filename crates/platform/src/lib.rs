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
mod linux;
#[cfg(target_os = "linux")]
mod linux_mounts;
#[cfg(target_os = "linux")]
mod linux_tz;
#[cfg(target_os = "linux")]
mod linux_wake;
#[cfg(target_os = "linux")]
mod linux_watch;
#[cfg(target_os = "linux")]
pub use linux::{
    Confinement, DirHandle, FileStamp, capabilities, current_uid, free_bytes, fs_space, io_error, is_hidden, join, kind_of_mode, lstat_stamp,
    open_existing_for_overwrite, open_file_follow, open_file_nofollow, path_to_raw, raw_to_path, rename_noreplace, rename_replace, split_parent,
};
#[cfg(target_os = "linux")]
pub use linux_mounts::{Mount, mounts, parse_mounts};
#[cfg(target_os = "linux")]
pub use linux_tz::{local_time_zone, zone_from};
#[cfg(target_os = "linux")]
pub use linux_wake::WakePipe;
#[cfg(all(target_os = "linux", feature = "fault-injection"))]
pub use linux_watch::set_watch_delay_for_tests;
#[cfg(target_os = "linux")]
pub use linux_watch::{WatchEvent, WatchId, Watcher};

#[cfg(not(target_os = "linux"))]
compile_error!("filecraft-platform: only the Linux backend exists in v1.0; Windows/macOS are TODO (SPEC D-10)");
