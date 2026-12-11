//! SB-T02 (FC-SB-02): copy-on-write. The base is read-only for the sandbox; every change lives in
//! the overlay; unchanged data is read live from the base; nothing is copied at start.
#![cfg(target_os = "linux")]

mod common;

use common::{create, digest, du, fixture, kind, ls, overwrite, raw, read, sandbox_dir, v, write};
use filecraft_model::{EntryKind, ErrorCode};
use filecraft_sandbox::{CreateOptions, State, WriteOptions};

#[test]
fn a_new_sandbox_shows_the_base_and_copies_nothing() {
    let fx = fixture("sb-new");
    fx.tmp.file("base/big.bin", &vec![1u8; 4 << 20]);
    let sb = create(&fx);
    assert_eq!(sb.info().state, State::Active);
    assert_eq!(sb.info().base, raw(&fx.base));
    assert_eq!(ls(&sb, ""), ["a-link.txt", "a.txt", "big.bin", "docs", "empty", "keep.txt"]);
    assert_eq!(ls(&sb, "docs"), ["deep", "readme.md"]);
    assert_eq!(read(&sb, "docs/deep/x.bin"), vec![7u8; 3000]);
    assert_eq!(kind(&sb, "docs"), Some(EntryKind::Dir));
    assert!(du(&sandbox_dir(&fx, &sb)) < 64 << 10, "no copy of the base at start: {} bytes", du(&sandbox_dir(&fx, &sb)));
}

#[test]
fn every_kind_of_change_lands_in_the_overlay_and_never_in_the_base() {
    let fx = fixture("sb-cow");
    let before = digest(&fx.base);
    let mut sb = create(&fx);
    write(&mut sb, "new.txt", b"new");
    overwrite(&mut sb, "a.txt", b"changed through the sandbox");
    sb.create_dir(&v("made")).unwrap();
    write(&mut sb, "made/inner.txt", b"inner");
    write(&mut sb, "docs/deep/added.txt", b"added");
    sb.remove(&v("keep.txt")).unwrap();
    sb.remove(&v("empty")).unwrap();
    sb.rename(&v("docs"), &v("documents")).unwrap();
    sb.rename(&v("documents/readme.md"), &v("README.md")).unwrap();
    overwrite(&mut sb, "documents/deep/x.bin", b"tiny");

    assert_eq!(digest(&fx.base), before, "the base is untouched");
    assert_eq!(ls(&sb, ""), ["README.md", "a-link.txt", "a.txt", "documents", "made", "new.txt"]);
    assert_eq!(ls(&sb, "documents"), ["deep"]);
    assert_eq!(ls(&sb, "documents/deep"), ["added.txt", "x.bin"]);
    assert_eq!(read(&sb, "a.txt"), b"changed through the sandbox");
    assert_eq!(read(&sb, "a-link.txt"), b"alpha", "the other name of a hard-linked base file keeps its content");
    assert_eq!(read(&sb, "README.md"), b"# readme");
    assert_eq!(read(&sb, "documents/deep/x.bin"), b"tiny");
    assert_eq!(read(&sb, "made/inner.txt"), b"inner");
    assert_eq!(kind(&sb, "keep.txt"), None);
    assert_eq!(kind(&sb, "docs"), None);
    assert_eq!(sb.stat(&v("docs/readme.md")).unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn unchanged_entries_are_read_live_from_the_base() {
    let fx = fixture("sb-live");
    let mut sb = create(&fx);
    sb.remove(&v("keep.txt")).unwrap();
    std::fs::write(fx.base.join("docs/readme.md"), b"edited outside").unwrap();
    std::fs::write(fx.base.join("appeared.txt"), b"later").unwrap();
    std::fs::write(fx.base.join("keep.txt"), b"recreated outside").unwrap();
    assert_eq!(read(&sb, "docs/readme.md"), b"edited outside", "not a snapshot");
    assert!(ls(&sb, "").contains(&"appeared.txt".to_owned()));
    assert_eq!(kind(&sb, "keep.txt"), None, "what the sandbox deleted stays deleted");
}

#[test]
fn renaming_a_base_directory_copies_no_content() {
    let fx = fixture("sb-mvdir");
    fx.tmp.file("base/heavy/one.bin", &vec![3u8; 2 << 20]);
    fx.tmp.file("base/heavy/sub/two.bin", &vec![4u8; 2 << 20]);
    let mut sb = create(&fx);
    let dir = sandbox_dir(&fx, &sb);
    sb.rename(&v("heavy"), &v("docs/heavy-moved")).unwrap();
    assert!(du(&dir) < 64 << 10, "metadata only (O-SB-04): {} bytes", du(&dir));
    assert_eq!(ls(&sb, "docs/heavy-moved"), ["one.bin", "sub"]);
    assert_eq!(read(&sb, "docs/heavy-moved/sub/two.bin").len(), 2 << 20);
    assert_eq!(kind(&sb, "heavy"), None);
    assert!(fx.base.join("heavy/sub/two.bin").exists());
}

#[test]
fn renamed_and_deleted_paths_compose() {
    let fx = fixture("sb-chain");
    let mut sb = create(&fx);
    sb.rename(&v("a.txt"), &v("b.txt")).unwrap();
    sb.rename(&v("b.txt"), &v("docs/c.txt")).unwrap();
    assert_eq!(read(&sb, "docs/c.txt"), b"alpha");
    write(&mut sb, "a.txt", b"a new a");
    assert_eq!(read(&sb, "a.txt"), b"a new a");
    sb.remove(&v("docs")).unwrap();
    assert_eq!(kind(&sb, "docs/c.txt"), None);
    sb.create_dir(&v("docs")).unwrap();
    assert!(ls(&sb, "docs").is_empty(), "a directory made where one was deleted does not show the old content");
}

#[test]
fn overlay_entries_carry_their_metadata() {
    let fx = fixture("sb-meta");
    let mut sb = create(&fx);
    let opts = WriteOptions { mode: 0o600, mtime_ns: Some(1_600_000_000_123_456_789), ..WriteOptions::default() };
    sb.write_file(&v("m.txt"), &mut &b"12345"[..], &opts).unwrap();
    let e = sb.stat(&v("m.txt")).unwrap();
    assert_eq!(e.kind, EntryKind::File);
    assert_eq!(e.size.known(), Some(5));
    assert_eq!(e.mode.known(), Some(0o600));
    assert_eq!(e.modified_ns.known(), Some(1_600_000_000_123_456_789));
    assert_eq!(e.identity, None, "no host identity leaks out of the sandbox");
    assert!(sb.list(&v("")).unwrap().iter().all(|e| e.identity.is_none()));
}

#[test]
fn refused_changes_have_no_effect() {
    let fx = fixture("sb-refuse");
    let mut sb = create(&fx);
    let g = sb.generation();
    let err = |r: Result<(), filecraft_model::FcError>| r.unwrap_err().code;
    assert_eq!(err(sb.write_file(&v("a.txt"), &mut &b"x"[..], &WriteOptions::default())), ErrorCode::AlreadyExists);
    assert_eq!(err(sb.write_file(&v("docs"), &mut &b"x"[..], &WriteOptions { replace: true, ..WriteOptions::default() })), ErrorCode::AlreadyExists);
    assert_eq!(err(sb.write_file(&v("missing/x"), &mut &b"x"[..], &WriteOptions::default())), ErrorCode::NotFound);
    assert_eq!(err(sb.write_file(&v("a.txt/x"), &mut &b"x"[..], &WriteOptions::default())), ErrorCode::NotADirectory);
    assert_eq!(err(sb.create_dir(&v("docs"))), ErrorCode::AlreadyExists);
    assert_eq!(err(sb.remove(&v("nothing"))), ErrorCode::NotFound);
    assert_eq!(err(sb.remove(&v(""))), ErrorCode::InvalidParams);
    assert_eq!(err(sb.rename(&v("docs"), &v("docs/deep/inside"))), ErrorCode::InvalidParams);
    assert_eq!(err(sb.rename(&v("a.txt"), &v("keep.txt"))), ErrorCode::AlreadyExists);
    assert_eq!(err(sb.rename(&v("nothing"), &v("x"))), ErrorCode::NotFound);
    assert_eq!(sb.generation(), g, "nothing was recorded");
    assert_eq!(read(&sb, "keep.txt"), b"keep");
}

#[test]
fn the_store_and_the_base_must_not_contain_each_other() {
    let fx = fixture("sb-nest");
    let inside = filecraft_sandbox::Store::open(&fx.base.join("state")).unwrap();
    let e = inside.create(&raw(&fx.base), &CreateOptions::default()).err().expect("store inside the base is refused");
    assert_eq!(e.code, ErrorCode::PolicyDenied);
    let e = fx.store.create(&raw(fx.store.path()), &CreateOptions::default()).err().expect("base inside the store is refused");
    assert_eq!(e.code, ErrorCode::PolicyDenied);
    let e = fx.store.create(&raw(fx.tmp.path()), &CreateOptions::default()).err().expect("a base holding the store is refused");
    assert_eq!(e.code, ErrorCode::PolicyDenied);
}
