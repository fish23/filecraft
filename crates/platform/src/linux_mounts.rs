//! The mounted filesystems a person would go to (FC-UX-02), from `/proc/self/mountinfo`.

use filecraft_model::RawPath;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mount {
    pub path: RawPath,
    pub filesystem: String,
    /// The device or the remote address.
    pub source: String,
    pub read_only: bool,
    /// Asking it for its space could hang when the other side is gone.
    pub remote: bool,
}

/// Kernel interfaces, not places with files.
const PSEUDO: [&str; 28] = [
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "debugfs",
    "tracefs",
    "pstore",
    "bpf",
    "configfs",
    "fusectl",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "ramfs",
    "nsfs",
    "efivarfs",
    "rpc_pipefs",
    "selinuxfs",
    "nfsd",
    "squashfs",
    "fuse.portal",
    "fuse.gvfsd-fuse",
    "fuse.snapfuse",
    "fuse.lxcfs",
];

/// `\040` and the like.
fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'\\').then(|| s.get(i + 1..i + 4)).flatten().and_then(|o| u8::from_str_radix(o, 8).ok());
        match code {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

/// The mounts in the text of `mountinfo`; one mounted over another hides it.
pub fn parse_mounts(text: &str) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for line in text.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let left: Vec<&str> = left.split(' ').collect();
        let right: Vec<&str> = right.split(' ').collect();
        let (Some(path), Some(options), [filesystem, source, ..]) = (left.get(4), left.get(5), right.as_slice()) else { continue };
        let path = unescape(path);
        out.retain(|m| m.path.as_bytes() != path);
        let under = |dir: &str| path.strip_prefix(dir.as_bytes()).is_some_and(|rest| rest.is_empty() || rest[0] == b'/');
        // Containers mount single files of `/etc`; tmpfs outside of `/tmp` belongs to the system.
        let system = ["/proc", "/sys", "/dev", "/etc"].iter().any(|d| under(d)) || *filesystem == "tmpfs" && (under("/run") || under("/var/lib"));
        if PSEUDO.contains(filesystem) || system && !under("/run/media") {
            continue;
        }
        let remote =
            ["nfs", "cifs", "smb", "fuse.sshfs", "fuse.rclone", "fuse.curlftpfs", "ceph", "glusterfs", "fuse.glusterfs", "afs", "9p", "davfs"]
                .iter()
                .any(|r| filesystem.starts_with(r));
        out.push(Mount {
            path: RawPath::from_bytes(path),
            filesystem: (*filesystem).to_owned(),
            source: String::from_utf8_lossy(&unescape(source)).into_owned(),
            read_only: options.split(',').any(|o| o == "ro"),
            remote,
        });
    }
    out.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    out
}

pub fn mounts() -> Vec<Mount> {
    parse_mounts(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_kept_and_kernel_interfaces_left_out() {
        let text = "\
21 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
22 21 0:20 / /proc rw,nosuid - proc proc rw
23 21 0:21 / /run rw - tmpfs tmpfs rw,size=1k
24 21 0:22 / /tmp rw - tmpfs tmpfs rw
25 23 8:17 / /run/media/me/My\\040Stick ro,nosuid - vfat /dev/sdb1 rw
26 21 0:30 / /mnt/nas rw shared:5 - nfs4 nas:/export rw
27 21 7:1 / /snap/core/1 ro - squashfs /dev/loop1 ro
28 21 8:2 / /home rw - ext4 /dev/sda2 rw
29 28 8:3 / /home rw - btrfs /dev/sda3 rw
30 21 8:1 /x /etc/hosts rw - ext4 /dev/sda1 rw
broken line
";
        let m = parse_mounts(text);
        let shown: Vec<(String, &str, bool, bool)> =
            m.iter().map(|m| (m.path.display_lossy(), m.filesystem.as_str(), m.read_only, m.remote)).collect();
        assert_eq!(
            shown,
            [
                ("/".into(), "ext4", false, false),
                ("/home".into(), "btrfs", false, false),
                ("/mnt/nas".into(), "nfs4", false, true),
                ("/run/media/me/My Stick".into(), "vfat", true, false),
                ("/tmp".into(), "tmpfs", false, false),
            ]
        );
    }
}
