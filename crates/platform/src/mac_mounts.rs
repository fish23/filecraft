//! The places a person would go to on macOS (FC-UX-02): the system volume and what is under
//! `/Volumes`, where the system mounts disks, images and network shares.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use filecraft_model::RawPath;

use crate::Mount;

fn text(raw: &[std::ffi::c_char]) -> String {
    let bytes: Vec<u8> = raw.iter().take_while(|c| **c != 0).map(|c| c.cast_unsigned()).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn mount(path: &Path) -> Option<Mount> {
    const READ_ONLY: u32 = 0x1; // MNT_RDONLY
    const LOCAL: u32 = 0x1000; // MNT_LOCAL
    let st = rustix::fs::statfs(path).ok()?;
    Some(Mount {
        path: RawPath::from_bytes(path.as_os_str().as_bytes().to_vec()),
        filesystem: text(&st.f_fstypename),
        source: text(&st.f_mntfromname),
        // The system volume is sealed, but `/` shows the writable data volume through it.
        read_only: st.f_flags & READ_ONLY != 0 && path != Path::new("/"),
        remote: st.f_flags & LOCAL == 0,
    })
}

pub fn mounts() -> Vec<Mount> {
    let system = std::fs::metadata("/").map(|m| m.dev()).ok();
    let mut volumes: Vec<PathBuf> = std::fs::read_dir("/Volumes")
        .into_iter()
        .flatten()
        .flatten()
        // The system volume is there as a link; a plain folder is not a volume.
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && Some(m.dev()) != system))
        .map(|e| e.path())
        .collect();
    volumes.sort();
    std::iter::once(PathBuf::from("/")).chain(volumes).filter_map(|p| mount(&p)).collect()
}
