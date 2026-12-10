//! Review P1 (D-32): the handle-relative operations every FileCraft write goes through. Names
//! only, never a symlink followed; confined handles pass their confinement on.
#![cfg(target_os = "linux")]

use std::os::unix::fs::symlink;
use std::sync::Arc;

use filecraft_model::{ErrorCode, FileIdentity, RawPath};
use filecraft_platform::{Confinement, DirChain, DirHandle, path_to_raw};
use filecraft_testkit::TempDir;

fn n(s: &str) -> RawPath {
    RawPath::from_bytes(s.as_bytes().to_vec())
}

fn open(p: &std::path::Path) -> DirHandle {
    DirHandle::open(&path_to_raw(p)).unwrap()
}

fn identity(dir: &DirHandle, name: &str) -> FileIdentity {
    let s = dir.stamp(&n(name)).unwrap().unwrap();
    FileIdentity { dev: s.dev, ino: s.ino }
}

#[test]
fn a_confined_handle_never_follows_a_symlink_and_passes_its_confinement_on() {
    let t = TempDir::new("h-confine");
    let inside = t.dir("in");
    t.dir("in/ok");
    t.dir("secret");
    symlink(t.path().join("secret"), inside.join("abs")).unwrap();
    symlink("ok", inside.join("inner")).unwrap();
    let root = open(&inside).confine(Arc::new(Confinement::snapshot().unwrap())).unwrap();
    for name in ["abs", "inner"] {
        assert_eq!(root.open_dir_nofollow(&n(name)).unwrap_err().code, ErrorCode::PolicyDenied, "{name}");
    }
    let ok = root.open_dir_nofollow(&n("ok")).unwrap();
    assert!(ok.is_confined(), "children inherit the confinement");
    // Unconfined handles do not follow a symlink either (one plain component).
    assert_eq!(open(&inside).open_dir_nofollow(&n("abs")).unwrap_err().code, ErrorCode::PolicyDenied);
}

#[test]
fn publish_never_replaces_without_replace_and_replaces_only_the_examined_file() {
    let t = TempDir::new("h-publish");
    let d = open(&t.dir("d"));
    let mut fill = |f: &mut std::fs::File| std::io::Write::write_all(f, b"new").map_err(|e| filecraft_platform::io_error(&e, "w"));
    d.publish(&n("a"), None, 0o644, &mut fill, &mut || Ok(())).unwrap();
    assert_eq!(std::fs::read(t.path().join("d/a")).unwrap(), b"new");
    let e = d.publish(&n("a"), None, 0o644, &mut fill, &mut || Ok(())).unwrap_err();
    assert_eq!(e.code, ErrorCode::AlreadyExists);
    // Replace: only while `a` is still the file examined.
    let examined = identity(&d, "a");
    // Replaced by another file (the old one is kept alive, so its inode number cannot be reused).
    std::fs::rename(t.path().join("d/a"), t.path().join("old")).unwrap();
    std::fs::write(t.path().join("d/a"), b"someone else's").unwrap();
    let e = d.publish(&n("a"), Some(examined), 0o644, &mut fill, &mut || Ok(())).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration);
    assert_eq!(std::fs::read(t.path().join("d/a")).unwrap(), b"someone else's");
    let examined = identity(&d, "a");
    d.publish(&n("a"), Some(examined), 0o644, &mut fill, &mut || Ok(())).unwrap();
    assert_eq!(std::fs::read(t.path().join("d/a")).unwrap(), b"new");
    // A failed check publishes nothing and leaves no staging file.
    let e = d.publish(&n("b"), None, 0o644, &mut fill, &mut || Err(filecraft_model::FcError::new(ErrorCode::StaleGeneration, "x"))).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration);
    let mut left: Vec<_> = std::fs::read_dir(t.path().join("d")).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["a"]);
}

#[test]
fn a_replace_never_writes_through_a_symlink_at_the_name() {
    let t = TempDir::new("h-link");
    let d = open(&t.dir("d"));
    std::fs::write(t.path().join("d/a"), b"old").unwrap();
    let examined = identity(&d, "a");
    let sentinel = t.file("outside/s", b"SENTINEL");
    std::fs::remove_file(t.path().join("d/a")).unwrap();
    symlink(&sentinel, t.path().join("d/a")).unwrap();
    let mut fill = |f: &mut std::fs::File| std::io::Write::write_all(f, b"new").map_err(|e| filecraft_platform::io_error(&e, "w"));
    assert!(d.publish(&n("a"), Some(examined), 0o644, &mut fill, &mut || Ok(())).is_err());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"SENTINEL");
}

#[test]
fn remove_tree_removes_links_never_their_targets() {
    let t = TempDir::new("h-rmtree");
    t.file("d/tree/a", b"a");
    t.file("keep/k", b"K");
    symlink(t.path().join("keep"), t.path().join("d/tree/link")).unwrap();
    let d = open(&t.path().join("d"));
    d.remove_tree(&n("tree")).unwrap();
    assert!(!t.path().join("d/tree").exists());
    assert_eq!(std::fs::read(t.path().join("keep/k")).unwrap(), b"K");
}

#[test]
fn rename_between_handles_never_replaces_unless_asked() {
    let t = TempDir::new("h-rename");
    t.file("a/x", b"1");
    t.file("b/x", b"2");
    let (a, b) = (open(&t.path().join("a")), open(&t.path().join("b")));
    assert_eq!(a.rename(&n("x"), &b, &n("x"), false).unwrap_err().code, ErrorCode::AlreadyExists);
    a.rename(&n("x"), &b, &n("y"), false).unwrap();
    assert_eq!(std::fs::read(t.path().join("b/y")).unwrap(), b"1");
    b.rename(&n("y"), &b, &n("x"), true).unwrap();
    assert_eq!(std::fs::read(t.path().join("b/x")).unwrap(), b"1");
}

#[test]
fn a_dir_chain_creates_only_real_directories() {
    let t = TempDir::new("h-chain");
    let base = Arc::new(open(&t.dir("base")));
    t.dir("elsewhere");
    symlink(t.path().join("elsewhere"), t.path().join("base/link")).unwrap();
    let mut c = DirChain::new(base);
    let d = c.at(&[n("a"), n("b")], true).unwrap();
    d.create_dir(&n("c"), 0o755).unwrap();
    assert!(t.path().join("base/a/b/c").is_dir());
    assert_eq!(c.at(&[n("link"), n("x")], true).unwrap_err().code, ErrorCode::PolicyDenied);
    assert!(!t.path().join("elsewhere/x").exists());
}
