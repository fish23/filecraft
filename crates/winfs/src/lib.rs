//! Files on Windows the way FileCraft needs them (SPEC FC-SEC-02): every operation goes through
//! an open directory and one entry name, so swapping a path in the meantime redirects nothing.
//!
//! - [`path`]: Windows paths ⇄ FileCraft's own form (`C:\a` ⇄ `/C:/a`, WTF-8), and which names
//!   are allowed. No system calls, built and tested everywhere.
//! - `Dir` (Windows only): the counterpart of `DirHandle` of `filecraft-platform`.
//!
//! All `unsafe` is in `sys.rs`; everything it exports is safe to call.

pub mod path;

#[cfg(windows)]
mod dir;
#[cfg(windows)]
#[allow(unsafe_code)]
mod sys;
#[cfg(windows)]
pub mod system;

#[cfg(windows)]
pub use dir::{Dir, Entry, Identity, Info, Kind, LinkRefused, identity, is_link_refused};
