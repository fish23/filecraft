//! AT-FC-SEC-01/02, AT-FC-PNL-05 (listing), AT-FC-ARC-07: Linux backend of filecraft-platform.
//! Hostile cases use real filesystem semantics in hermetic temp directories.
#![cfg(target_os = "linux")]

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use filecraft_model::{EntryKind, ErrorCode, RawPath};
use filecraft_platform::{DirHandle, Root, capabilities, path_to_raw, raw_to_path};
use filecraft_testkit::TempDir;

fn raw(p: &Path) -> RawPath {
    path_to_raw(p)
}

fn names(entries: &[filecraft_model::Entry]) -> Vec<Vec<u8>> {
    let mut v: Vec<_> = entries.iter().map(|e| e.name.as_bytes().to_vec()).collect();
    v.sort();
    v
}

#[test]
fn capabilities_of_this_kernel() {
    let c = capabilities();
    assert!(c.fd_relative_open);
    assert!(c.resolve_beneath, "openat2 RESOLVE_BENEATH expected on Linux >= 5.6");
    assert!(c.posix_mode && c.symlinks && c.case_sensitive);
}

#[test]
fn raw_path_conversion_is_lossless() {
    let p = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff\x80x"));
    assert_eq!(raw_to_path(&raw(p)), p);
}

#[test]
fn listing_returns_raw_names_kinds_and_sizes_without_following_links() {
    let t = TempDir::new("list");
    t.file("a.txt", b"hello");
    t.dir("sub");
    let bad = std::ffi::OsStr::from_bytes(b"\xffbad\x80");
    std::fs::write(t.path().join(bad), b"x").unwrap();
    symlink("a.txt", t.path().join("link")).unwrap();
    symlink("/nonexistent/target", t.path().join("dangling")).unwrap();
    std::os::unix::net::UnixListener::bind(t.path().join("sock")).unwrap();

    let dir = DirHandle::open(&raw(t.path())).unwrap();
    let entries = dir.list().unwrap();
    assert_eq!(
        names(&entries),
        vec![b"a.txt".to_vec(), b"dangling".to_vec(), b"link".to_vec(), b"sock".to_vec(), b"sub".to_vec(), b"\xffbad\x80".to_vec()]
    );
    let by = |n: &[u8]| entries.iter().find(|e| e.name.as_bytes() == n).unwrap();
    assert_eq!(by(b"a.txt").kind, EntryKind::File);
    assert_eq!(by(b"a.txt").size.known(), Some(5));
    assert_eq!(by(b"sub").kind, EntryKind::Dir);
    assert_eq!(by(b"link").kind, EntryKind::Symlink);
    assert_eq!(by(b"dangling").kind, EntryKind::Symlink);
    assert_eq!(by(b"sock").kind, EntryKind::Other);
    assert!(by(b"a.txt").identity.is_some());
    assert!(by(b"a.txt").modified_ns.known().is_some());
}

#[test]
fn opening_missing_or_non_directory_is_a_structured_error() {
    let t = TempDir::new("open");
    let f = t.file("f", b"");
    assert_eq!(DirHandle::open(&raw(&f)).unwrap_err().code, ErrorCode::NotADirectory);
    assert_eq!(DirHandle::open(&raw(&t.path().join("missing"))).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(DirHandle::open(&RawPath::from_bytes(b"relative/path".to_vec())).unwrap_err().code, ErrorCode::InvalidParams);
}

#[test]
fn root_maps_paths_by_components_not_by_string_prefix() {
    let t = TempDir::new("root");
    let inside = t.dir("in");
    t.dir("in2");
    let root = Root::open(&raw(&inside)).unwrap();
    assert_eq!(root.relative(&raw(&inside.join("a/b"))).unwrap().as_bytes(), b"a/b");
    assert_eq!(root.relative(&raw(&inside)).unwrap().as_bytes(), b".");
    for outside in [t.path().join("in2"), t.path().join("in2/x"), t.path().to_path_buf()] {
        assert_eq!(root.relative(&raw(&outside)).unwrap_err().code, ErrorCode::OutsideRoot, "{outside:?}");
    }
}

#[test]
fn root_rejects_dot_dot_components_even_if_they_land_inside() {
    let t = TempDir::new("dotdot");
    let inside = t.dir("in/a");
    let root = Root::open(&raw(&t.path().join("in"))).unwrap();
    let sneaky = inside.join("../a");
    assert_eq!(root.relative(&raw(&sneaky)).unwrap_err().code, ErrorCode::OutsideRoot);
}

#[test]
fn symlink_escape_from_a_root_is_refused_by_the_kernel_check() {
    let t = TempDir::new("escape");
    let inside = t.dir("in");
    let secret = t.dir("secret");
    std::fs::write(secret.join("s.txt"), b"secret").unwrap();
    symlink(&secret, inside.join("abs")).unwrap();
    symlink("../secret", inside.join("rel")).unwrap();
    t.dir("in/ok");
    symlink("ok", inside.join("inner")).unwrap();
    let root = Root::open(&raw(&inside)).unwrap();
    for name in ["abs", "rel"] {
        let e = root.open_dir(&raw(&inside.join(name))).unwrap_err();
        assert_eq!(e.code, ErrorCode::OutsideRoot, "{name}");
    }
    assert!(root.open_dir(&raw(&inside.join("inner"))).is_ok(), "symlink resolving inside the root is fine");
}

#[test]
fn a_root_handle_keeps_pointing_at_the_same_directory_after_a_rename_race() {
    let t = TempDir::new("toctou");
    let inside = t.dir("in");
    std::fs::write(inside.join("original"), b"").unwrap();
    let root = Root::open(&raw(&inside)).unwrap();
    std::fs::rename(&inside, t.path().join("moved")).unwrap();
    std::fs::create_dir(&inside).unwrap();
    std::fs::write(inside.join("impostor"), b"").unwrap();
    let listed = root.open_dir(&raw(&inside)).unwrap().list().unwrap();
    assert_eq!(names(&listed), vec![b"original".to_vec()]);
}

#[test]
#[ignore = "needs a non-root user: root bypasses directory permissions"]
fn unreadable_directory_is_permission_denied() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("perm");
    let d = t.dir("locked");
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o000)).unwrap();
    let e = DirHandle::open(&raw(&d)).unwrap_err();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
}
