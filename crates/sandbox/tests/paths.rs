//! SB-T09, first part (FC-SB-09): sandbox paths are relative and canonical; the base is walked
//! one handle at a time and never through a symlink; special files are never opened; changes to
//! a symlink or a hard-linked file never reach what it points at.
#![cfg(target_os = "linux")]

mod common;

use std::time::Duration;

use common::{create, digest, fixture, kind, ls, overwrite, read, v};
use filecraft_model::{EntryKind, ErrorCode};
use filecraft_sandbox::VPath;
use filecraft_testkit::{TempDir, within};

#[test]
fn only_canonical_relative_paths_are_accepted() {
    for bad in [&b"/etc"[..], b"..", b"a/..", b"../x", b"a/../b", b"./a", b"a/.", b"a//b", b"a/", b"a\0b", b"/"] {
        let e = VPath::parse(bad).err().unwrap_or_else(|| panic!("{:?} accepted", String::from_utf8_lossy(bad)));
        assert_eq!(e.code, ErrorCode::InvalidParams, "{:?}", String::from_utf8_lossy(bad));
    }
    assert!(VPath::parse(b"").unwrap().is_root());
    assert!(VPath::parse(b".").unwrap().is_root());
    assert_eq!(VPath::parse(b"a/b c/\xff").unwrap().as_bytes(), b"a/b c/\xff", "byte-exact, not UTF-8 bound");
    assert_eq!(VPath::parse(b"...").unwrap().as_bytes(), b"...", "only . and .. are special");
}

#[test]
fn symlinks_in_the_base_are_listed_but_never_followed() {
    let fx = fixture("sbp-link");
    let outside = TempDir::new("sbp-outside");
    outside.file("secret.txt", b"secret");
    std::os::unix::fs::symlink(outside.path(), fx.base.join("to-outside")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.txt"), fx.base.join("secret-link")).unwrap();
    let outside_before = digest(outside.path());
    let mut sb = create(&fx);
    assert_eq!(kind(&sb, "to-outside"), Some(EntryKind::Symlink));
    assert_eq!(sb.list(&v("to-outside")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(sb.stat(&v("to-outside/secret.txt")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(sb.open_read(&v("secret-link")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(
        sb.write_file(&v("to-outside/new.txt"), &mut &b"x"[..], &filecraft_sandbox::WriteOptions::default()).unwrap_err().code,
        ErrorCode::PolicyDenied
    );
    overwrite(&mut sb, "secret-link", b"replaces the link in the overlay");
    assert_eq!(read(&sb, "secret-link"), b"replaces the link in the overlay");
    sb.rename(&v("to-outside"), &v("renamed-link")).unwrap();
    assert_eq!(kind(&sb, "renamed-link"), Some(EntryKind::Symlink), "a link is moved as a link");
    sb.remove(&v("renamed-link")).unwrap();
    assert_eq!(digest(outside.path()), outside_before, "nothing outside the base changed");
    assert!(std::fs::symlink_metadata(fx.base.join("to-outside")).unwrap().file_type().is_symlink());
}

#[test]
fn a_symlinked_directory_on_the_way_is_not_entered_even_if_swapped_in_later() {
    let fx = fixture("sbp-swap");
    let outside = TempDir::new("sbp-swap-out");
    outside.file("deep/x.bin", b"outside");
    let sb = create(&fx);
    std::fs::rename(fx.base.join("docs"), fx.tmp.path().join("docs-away")).unwrap();
    std::os::unix::fs::symlink(outside.path(), fx.base.join("docs")).unwrap();
    assert_eq!(sb.open_read(&v("docs/deep/x.bin")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(sb.list(&v("docs")).unwrap_err().code, ErrorCode::PolicyDenied);
}

#[test]
fn special_files_are_listed_but_never_opened() {
    let fx = fixture("sbp-fifo");
    fx.tmp.fifo("base/pipe");
    let sb = create(&fx);
    assert_eq!(kind(&sb, "pipe"), Some(EntryKind::Other));
    let code = within(Duration::from_secs(5), "open a FIFO in the sandbox", move || sb.open_read(&v("pipe")).unwrap_err().code);
    assert_eq!(code, ErrorCode::InvalidParams);
}

#[test]
fn non_utf8_names_round_trip() {
    let fx = fixture("sbp-bytes");
    let name = std::ffi::OsStr::from_encoded_bytes_unchecked_safe(b"caf\xe9.txt");
    std::fs::write(fx.base.join(name), b"latin-1").unwrap();
    let mut sb = create(&fx);
    let p = VPath::parse(b"caf\xe9.txt").unwrap();
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut sb.open_read(&p).unwrap(), &mut out).unwrap();
    assert_eq!(out, b"latin-1");
    sb.rename(&p, &VPath::parse(b"docs/\xff\xfe").unwrap()).unwrap();
    assert!(sb.list(&v("docs")).unwrap().iter().any(|e| e.name.as_bytes() == b"\xff\xfe"));
    assert!(!ls(&sb, "").iter().any(|n| n.starts_with("caf")));
}

/// `OsStr::from_encoded_bytes_unchecked` without `unsafe` (forbidden in the workspace).
trait FromBytes {
    fn from_encoded_bytes_unchecked_safe(b: &[u8]) -> &std::ffi::OsStr;
}

impl FromBytes for std::ffi::OsStr {
    fn from_encoded_bytes_unchecked_safe(b: &[u8]) -> &std::ffi::OsStr {
        std::os::unix::ffi::OsStrExt::from_bytes(b)
    }
}
