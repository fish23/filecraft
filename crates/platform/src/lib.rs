//! Platform capabilities and backends (SPEC §1.3, FC-ARC-07). This crate and the hosts'
//! bootstrap are the only places with `cfg(target_os)`; everything above talks to the
//! capability-described API here.

mod caps;
pub use caps::Capabilities;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_watch;
#[cfg(target_os = "linux")]
pub use linux::{
    DirHandle, FileStamp, Root, capabilities, current_uid, free_bytes, io_error, is_hidden, join, lstat_stamp, open_file_nofollow, path_to_raw,
    raw_to_path, rename_noreplace, rename_replace, split_parent,
};
#[cfg(target_os = "linux")]
pub use linux_watch::{WatchEvent, WatchId, Watcher};

#[cfg(not(target_os = "linux"))]
compile_error!("filecraft-platform: only the Linux backend exists in v1.0; Windows/macOS are TODO (SPEC D-10)");
