//! AT-FC-FS-01/02/04 (slice): F6 move and rename. Same filesystem = no-clobber rename (identity
//! kept); across filesystems = copy → verified publish → only then the source is removed.
#![cfg(target_os = "linux")]

use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent, RawPath};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, rename_entry, run_move};
use filecraft_testkit::TempDir;

struct Quiet;

impl OpUi for Quiet {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false }
    }
    fn progress(&mut self, _ev: &ProgressEvent) {}
    fn cancelled(&self) -> bool {
        false
    }
}

fn opts(policy: CollisionPolicy) -> CopyOptions {
    CopyOptions { policy, ..CopyOptions::default() }
}

/// A second filesystem for cross-device moves (tmpfs on this machine).
fn other_fs() -> TempDir {
    let shm = Path::new("/dev/shm");
    assert!(shm.is_dir(), "cross-device tests need /dev/shm (a second filesystem)");
    let t = TempDir::new_in(shm, "xdev");
    assert_ne!(
        std::fs::metadata(t.path()).unwrap().dev(),
        std::fs::metadata(std::env::temp_dir()).unwrap().dev(),
        "/dev/shm must be another filesystem than the temp dir"
    );
    t
}

#[test]
fn same_filesystem_move_renames_and_keeps_identity() {
    let t = TempDir::new("mv");
    let f = t.file("src/a.txt", b"A");
    t.file("src/tree/inner.txt", b"I");
    let dst = t.dir("dst");
    let ino = std::fs::metadata(&f).unwrap().ino();
    let r = run_move(&[f.clone(), t.path().join("src/tree")], &dst, &opts(CollisionPolicy::Fail), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Completed);
    assert!(!f.exists() && !t.path().join("src/tree").exists());
    assert_eq!(std::fs::metadata(dst.join("a.txt")).unwrap().ino(), ino, "a rename, not a copy");
    assert_eq!(std::fs::read(dst.join("tree/inner.txt")).unwrap(), b"I");
}

#[test]
fn move_collisions_follow_the_policy_and_never_clobber_silently() {
    let t = TempDir::new("mvcoll");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a"), b"old").unwrap();
    let a = t.file("src/a", b"new");

    let r = run_move(std::slice::from_ref(&a), &dst, &opts(CollisionPolicy::Fail), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Failed);
    assert_eq!(r.failed[0].1.code, ErrorCode::AlreadyExists);
    assert!(a.exists());
    assert_eq!(std::fs::read(dst.join("a")).unwrap(), b"old");

    let r = run_move(std::slice::from_ref(&a), &dst, &opts(CollisionPolicy::Skip), &mut Quiet).unwrap();
    assert_eq!((r.state, r.skipped), (OpState::Completed, 1));
    assert!(a.exists());

    let r = run_move(std::slice::from_ref(&a), &dst, &opts(CollisionPolicy::Rename), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(std::fs::read(dst.join("a (2)")).unwrap(), b"new");

    let b = t.file("src/a", b"newest");
    let r = run_move(&[b], &dst, &opts(CollisionPolicy::Overwrite), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(std::fs::read(dst.join("a")).unwrap(), b"newest");
}

#[test]
fn moving_into_itself_is_refused() {
    let t = TempDir::new("mvself");
    let inner = t.dir("tree/inner");
    let e = run_move(&[t.path().join("tree")], &inner, &opts(CollisionPolicy::Fail), &mut Quiet).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(inner.is_dir());
}

#[test]
fn cross_filesystem_move_copies_then_removes_the_source() {
    let t = TempDir::new("xsrc");
    t.file("tree/a/b.txt", b"B");
    symlink("a/b.txt", t.path().join("tree/link")).unwrap();
    let f = t.file("single.bin", &[7u8; 10_000]);
    let other = other_fs();
    let r = run_move(&[t.path().join("tree"), f.clone()], other.path(), &opts(CollisionPolicy::Fail), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    assert_eq!(std::fs::read(other.path().join("tree/a/b.txt")).unwrap(), b"B");
    assert_eq!(std::fs::read_link(other.path().join("tree/link")).unwrap(), Path::new("a/b.txt"));
    assert_eq!(std::fs::read(other.path().join("single.bin")).unwrap(), vec![7u8; 10_000]);
    assert!(!t.path().join("tree").exists() && !f.exists(), "sources removed only after the copy");
}

#[test]
fn cross_filesystem_move_keeps_the_source_when_anything_failed() {
    let t = TempDir::new("xkeep");
    t.file("tree/ok.txt", b"ok");
    std::os::unix::net::UnixListener::bind(t.path().join("tree/sock")).unwrap();
    let other = other_fs();
    let r = run_move(&[t.path().join("tree")], other.path(), &opts(CollisionPolicy::Fail), &mut Quiet).unwrap();
    assert_eq!(r.state, OpState::Partial);
    assert!(t.path().join("tree/ok.txt").exists(), "no data loss: the source tree stays");
    assert!(t.path().join("tree/sock").exists());
}

#[test]
fn rename_in_place_without_clobbering() {
    let t = TempDir::new("ren");
    let a = t.file("a.txt", b"A");
    t.file("b.txt", b"B");
    let new = rename_entry(&a, &RawPath::from_bytes(b"c.txt".to_vec())).unwrap();
    assert_eq!(new, t.path().join("c.txt"));
    assert_eq!(std::fs::read(&new).unwrap(), b"A");
    let e = rename_entry(&new, &RawPath::from_bytes(b"b.txt".to_vec())).unwrap_err();
    assert_eq!(e.code, ErrorCode::AlreadyExists);
    assert_eq!(std::fs::read(t.path().join("b.txt")).unwrap(), b"B");
    for bad in [&b"x/y"[..], b"..", b".", b""] {
        assert_eq!(rename_entry(&new, &RawPath::from_bytes(bad.to_vec())).unwrap_err().code, ErrorCode::InvalidParams, "{bad:?}");
    }
    let upper = rename_entry(&new, &RawPath::from_bytes(b"C.TXT".to_vec())).unwrap();
    assert_eq!(std::fs::read(upper).unwrap(), b"A", "case-only rename");
}
