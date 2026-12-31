//! macOS has no `/proc`: the working directory of another process comes from `proc_pidinfo`.
#![cfg(target_os = "macos")]

use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// The working directory of the user's process `pid`.
pub fn working_directory(pid: u32) -> Option<PathBuf> {
    let pid = i32::try_from(pid).ok()?;
    let size = i32::try_from(size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: a structure of numbers and byte arrays, for which all zeros is a value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer is to a live structure of exactly the stated size.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    // `libc` has the path as rows of 32; it is one array of bytes.
    let bytes: Vec<u8> = info.pvi_cdir.vip_path.as_flattened().iter().map(|c| c.cast_unsigned()).collect();
    let path = CStr::from_bytes_until_nul(&bytes).ok()?.to_bytes();
    (!path.is_empty()).then(|| OsStr::from_bytes(path).into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn our_own_and_a_childs_directory() {
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(super::working_directory(std::process::id()), Some(here));
        let mut child = std::process::Command::new("/bin/sleep").arg("30").current_dir("/usr/lib").spawn().unwrap();
        assert_eq!(super::working_directory(child.id()).as_deref(), Some(std::path::Path::new("/usr/lib")));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(super::working_directory(child.id()), None);
    }
}
