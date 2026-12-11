//! SB-T09 (FC-SB-09): the sandbox boundary against a hostile base — a directory swapped for a
//! symbolic link before or during the commit (TOCTOU), hard links shared with files outside the
//! base — and SB-T10 (FC-SB-10) platform details: names committed byte for byte. Whatever
//! happens, nothing outside the base changes and an incomplete commit is never reported as done.
#![cfg(target_os = "linux")]

mod common;

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use common::{TrashEnv, create, digest, fixture, overwrite, raw, v, write};
use filecraft_model::ErrorCode;
use filecraft_sandbox::{State, VPath, WriteOptions};

/// A tree outside the base, with a file the attacker hopes to replace.
fn outside(fx: &common::Fx) -> std::path::PathBuf {
    fx.tmp.file("outside/readme.md", b"outside, never to change");
    fx.tmp.file("outside/deep/x.bin", b"outside x");
    fx.tmp.path().join("outside")
}

/// Moves `docs` of the base away and puts a symbolic link to `target` in its place.
fn swap_docs(base: &Path, target: &Path) {
    std::fs::rename(base.join("docs"), base.join("docs-moved")).unwrap();
    std::os::unix::fs::symlink(target, base.join("docs")).unwrap();
}

#[test]
fn a_directory_swapped_for_a_symlink_before_the_commit_is_a_conflict() {
    let fx = fixture("sbh-swap");
    let out = outside(&fx);
    let mut sb = create(&fx);
    write(&mut sb, "docs/new.txt", b"new in docs");
    overwrite(&mut sb, "docs/readme.md", b"changed readme");
    overwrite(&mut sb, "docs/deep/x.bin", b"changed x");
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    swap_docs(&fx.base, &out);
    let (outside_before, moved_before) = (digest(&out), digest(&fx.base.join("docs-moved")));
    let mut review = fx.store.review(id).unwrap();
    let mut env = TrashEnv::new(&fx);
    let val = review.validate(&env).unwrap();
    assert!(!val.ok(), "a replaced directory is a conflict");
    let e = review.commit(g, &mut env).unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict, "{e:?}");
    drop(review);
    assert_eq!(digest(&out), outside_before, "nothing outside the base changed");
    assert_eq!(digest(&fx.base.join("docs-moved")), moved_before);
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
}

#[test]
fn a_swap_during_the_commit_never_reaches_outside() {
    let fx = fixture("sbh-race");
    let out = outside(&fx);
    let mut sb = create(&fx);
    write(&mut sb, "docs/new.txt", b"new in docs");
    overwrite(&mut sb, "docs/readme.md", b"changed readme");
    sb.remove(&v("docs/deep/x.bin")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    let outside_before = digest(&out);
    let mut review = fx.store.review(id).unwrap();
    let mut env = TrashEnv::new(&fx);
    assert!(review.validate(&env).unwrap().ok());
    // After the last validation, before the first step: another process swaps the directory.
    let (base, target) = (fx.base.clone(), out.clone());
    filecraft_sandbox::race::set("sandbox.commit_planned", move || swap_docs(&base, &target));
    let r = review.commit(g, &mut env);
    filecraft_sandbox::race::clear();
    assert!(r.is_err(), "the commit cannot complete through a symlink: {r:?}");
    drop(review);
    assert_eq!(digest(&out), outside_before, "nothing outside the base changed");
    assert_eq!(std::fs::read(fx.base.join("docs-moved/readme.md")).unwrap(), b"# readme");
    assert!(!fx.base.join("docs-moved/new.txt").exists());
    assert_ne!(fx.store.info(id).unwrap().state, State::Committed, "never reported as done");
    assert!(std::fs::read_dir(&env.dir).unwrap().next().is_none(), "nothing went to the trash through the link");
}

#[test]
fn hard_links_never_carry_a_change_outside_the_base() {
    let fx = fixture("sbh-hardlink");
    fx.tmp.dir("outside");
    let ext = fx.tmp.path().join("outside/a-ext.txt");
    let keep_ext = fx.tmp.path().join("outside/keep-ext.txt");
    std::fs::hard_link(fx.base.join("a.txt"), &ext).unwrap();
    std::fs::hard_link(fx.base.join("keep.txt"), &keep_ext).unwrap();
    let mut sb = create(&fx);
    overwrite(&mut sb, "a.txt", b"changed in the sandbox");
    sb.remove(&v("keep.txt")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    let mut review = fx.store.review(id).unwrap();
    review.commit(g, &mut TrashEnv::new(&fx)).unwrap();
    drop(review);
    assert_eq!(std::fs::read(fx.base.join("a.txt")).unwrap(), b"changed in the sandbox");
    assert_eq!(std::fs::read(&ext).unwrap(), b"alpha", "the other name keeps its content (a new inode, not a write in place)");
    assert_eq!(std::fs::read(fx.base.join("a-link.txt")).unwrap(), b"alpha", "the second name in the base too");
    assert_eq!(std::fs::read(&keep_ext).unwrap(), b"keep");
    assert!(!fx.base.join("keep.txt").exists());
}

#[test]
fn names_are_committed_byte_for_byte() {
    let fx = fixture("sbh-names");
    let names: Vec<Vec<u8>> = vec![
        b"\xff\xfe-not-utf8.bin".to_vec(),
        b"line\nbreak.txt".to_vec(),
        b"back\\slash:colon*.txt".to_vec(),
        b" leading and trailing ".to_vec(),
        vec![b'n'; 255],
        "\u{10348} unicode \u{e9}.txt".as_bytes().to_vec(),
    ];
    let mut sb = create(&fx);
    sb.create_dir(&VPath::parse(b"\xc0dir").unwrap()).unwrap();
    for (i, n) in names.iter().enumerate() {
        let p = VPath::parse(n).unwrap();
        sb.write_file(&p, &mut &format!("content {i}").into_bytes()[..], &WriteOptions::default()).unwrap();
    }
    sb.rename(&VPath::parse(&names[0]).unwrap(), &VPath::parse(b"\xc0dir/\xfe\xff-moved").unwrap()).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    let mut review = fx.store.review(id).unwrap();
    review.commit(g, &mut TrashEnv::new(&fx)).unwrap();
    drop(review);
    let at = |b: &[u8]| fx.base.join(std::ffi::OsStr::from_bytes(b));
    for (i, n) in names.iter().enumerate().skip(1) {
        assert_eq!(std::fs::read(at(n)).unwrap(), format!("content {i}").into_bytes(), "{n:?}");
    }
    assert_eq!(std::fs::read(at(b"\xc0dir/\xfe\xff-moved")).unwrap(), b"content 0");
    assert!(!at(&names[0]).exists());
    let raw_names: Vec<Vec<u8>> = std::fs::read_dir(&fx.base).unwrap().map(|e| e.unwrap().file_name().as_bytes().to_vec()).collect();
    for n in &names[1..] {
        assert!(raw_names.contains(n), "{n:?} exactly");
    }
    let _ = raw(&fx.base);
}
