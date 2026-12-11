//! Shared fixtures of the SandboxFS tests: a base tree, a store outside it, and a digest of
//! everything observable about the base (to prove it never changes, FC-SB-02).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use filecraft_model::{Entry, EntryKind, RawPath};
use filecraft_sandbox::{CreateOptions, DiskReserve, Sandbox, Store, VPath, WriteOptions};
use filecraft_testkit::TempDir;

pub struct Fx {
    pub tmp: TempDir,
    pub base: PathBuf,
    pub store: Store,
}

/// `base/` with files, a nested directory and a hard link; the store in `state/sandboxes`.
pub fn fixture(tag: &str) -> Fx {
    let tmp = TempDir::new(tag);
    tmp.file("base/a.txt", b"alpha");
    tmp.file("base/docs/readme.md", b"# readme");
    tmp.file("base/docs/deep/x.bin", &[7u8; 3000]);
    tmp.file("base/keep.txt", b"keep");
    tmp.dir("base/empty");
    std::fs::hard_link(tmp.path().join("base/a.txt"), tmp.path().join("base/a-link.txt")).unwrap();
    let base = tmp.path().join("base");
    // No disk reserve: these tests must not depend on how full the machine's disk is
    // (FC-QA-04); the reserve itself is tested in `quota.rs`.
    let store = Store::open(&tmp.path().join("state/sandboxes")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    Fx { tmp, base, store }
}

pub fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

pub fn v(s: &str) -> VPath {
    VPath::parse(s.as_bytes()).unwrap()
}

pub fn create(fx: &Fx) -> Sandbox {
    fx.store.create(&raw(&fx.base), &CreateOptions::default()).unwrap()
}

pub fn write(sb: &mut Sandbox, path: &str, data: &[u8]) {
    sb.write_file(&v(path), &mut &data[..], &WriteOptions::default()).unwrap();
}

pub fn overwrite(sb: &mut Sandbox, path: &str, data: &[u8]) {
    sb.write_file(&v(path), &mut &data[..], &WriteOptions { replace: true, ..WriteOptions::default() }).unwrap();
}

pub fn read(sb: &Sandbox, path: &str) -> Vec<u8> {
    let mut out = Vec::new();
    sb.open_read(&v(path)).unwrap().read_to_end(&mut out).unwrap();
    out
}

pub fn names(entries: &[Entry]) -> Vec<String> {
    let mut n: Vec<String> = entries.iter().map(|e| e.name.display_lossy()).collect();
    n.sort();
    n
}

pub fn ls(sb: &Sandbox, dir: &str) -> Vec<String> {
    names(&sb.list(&v(dir)).unwrap())
}

pub fn kind(sb: &Sandbox, path: &str) -> Option<EntryKind> {
    sb.stat(&v(path)).ok().map(|e| e.kind)
}

/// Everything observable about a tree: per relative path its kind, size, mode, mtime, inode,
/// link count and content (files) or target (symlinks).
pub fn digest(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in entries {
            let m = std::fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let content = if m.file_type().is_file() {
                format!("{:?}", std::fs::read(&p).unwrap())
            } else if m.file_type().is_symlink() {
                std::fs::read_link(&p).unwrap().display().to_string()
            } else {
                String::new()
            };
            out.insert(
                rel,
                format!(
                    "{:?} {} {:o} {} {} {} {}",
                    m.file_type(),
                    m.len(),
                    m.mode(),
                    m.mtime_nsec() + m.mtime() * 1_000_000_000,
                    m.ino(),
                    m.nlink(),
                    content
                ),
            );
            if m.file_type().is_dir() {
                walk(root, &p, out);
            }
        }
    }
    walk(root, root, &mut out);
    out
}

/// Bytes under `dir` (apparent sizes).
pub fn du(dir: &Path) -> u64 {
    let mut total = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let m = std::fs::symlink_metadata(&p).unwrap();
        total += if m.is_dir() { du(&p) } else { m.len() };
    }
    total
}

/// The sandbox's own directory in the store.
pub fn sandbox_dir(fx: &Fx, sb: &Sandbox) -> PathBuf {
    fx.store.path().join(sb.id().as_hex())
}

/// A commit environment with no write-scope limits whose trash is `dir` (renames into it).
pub struct TrashEnv {
    pub dir: PathBuf,
    pub count: usize,
    /// The trash refuses the item with this number once.
    pub fail_at: Option<usize>,
}

impl TrashEnv {
    pub fn new(fx: &Fx) -> TrashEnv {
        let dir = fx.tmp.path().join("trash");
        std::fs::create_dir_all(&dir).unwrap();
        TrashEnv { dir, count: 0, fail_at: None }
    }
}

impl filecraft_sandbox::CommitEnv for TrashEnv {
    fn may_write(&self, _rel: &VPath, _removes: bool) -> Result<(), filecraft_model::FcError> {
        Ok(())
    }

    fn can_trash(&self) -> Result<(), filecraft_model::FcError> {
        Ok(())
    }

    fn trash(&mut self, path: &RawPath) -> Result<(), filecraft_model::FcError> {
        use std::os::unix::ffi::OsStrExt;
        if self.fail_at == Some(self.count) {
            self.fail_at = None;
            return Err(filecraft_model::FcError::new(filecraft_model::ErrorCode::PermissionDenied, "the trash refused"));
        }
        let p = Path::new(std::ffi::OsStr::from_bytes(path.as_bytes()));
        std::fs::rename(p, self.dir.join(self.count.to_string())).unwrap();
        self.count += 1;
        Ok(())
    }
}
