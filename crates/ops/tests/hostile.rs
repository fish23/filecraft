//! Review findings B2, B4, B5 (2026-12-10): a concurrent change at a precise moment (race hooks of
//! the `fault-injection` feature), a source that vanishes mid-move, and names that are not UTF-8.
//! The hooks model a hostile or simply busy process acting exactly between check and use.
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, plan_copy, race, run_copy, run_move, trash};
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

/// Clears this thread's race hooks when the test ends (also on panic).
struct Hooks;

impl Drop for Hooks {
    fn drop(&mut self) {
        race::clear();
    }
}

fn opts(policy: CollisionPolicy) -> CopyOptions {
    CopyOptions { policy, ..CopyOptions::default() }
}

fn bytes_name(dir: &Path, name: &[u8]) -> PathBuf {
    dir.join(OsStr::from_bytes(name))
}

fn raw_names(dir: &Path) -> Vec<Vec<u8>> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().as_bytes().to_vec()).collect();
    v.sort();
    v
}

// ------------------------------------------------------------------------------------- B2

#[test]
fn direct_write_never_removes_a_file_it_did_not_create() {
    let _h = Hooks;
    let t = TempDir::new("hostile-direct-new");
    t.file("src/a.txt", b"new content");
    let dst = t.dir("dst");
    let foreign = dst.join("a.txt");
    let f2 = foreign.clone();
    // Between the collision check (nothing there) and the exclusive create, someone else creates it.
    race::set("copy.direct.before_open", move || std::fs::write(&f2, b"FOREIGN").unwrap());
    let plan = plan_copy(&[t.path().join("src/a.txt")], &dst).unwrap();
    let r = run_copy(&plan, &CopyOptions { direct: true, ..opts(CollisionPolicy::Fail) }, &mut Quiet);
    assert_eq!(r.state, OpState::Failed, "{r:?}");
    assert_eq!(r.failed[0].1.code, ErrorCode::AlreadyExists);
    assert_eq!(std::fs::read(&foreign).unwrap(), b"FOREIGN", "the other process's file must survive");
}

#[test]
fn direct_overwrite_never_writes_through_a_swapped_in_symlink() {
    let _h = Hooks;
    let t = TempDir::new("hostile-direct-link");
    t.file("src/a.txt", b"new content");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a.txt"), b"old").unwrap();
    let sentinel = t.file("outside/sentinel.txt", b"SENTINEL");
    let (target, s2) = (dst.join("a.txt"), sentinel.clone());
    // The checked regular target is replaced by a link to a file elsewhere right before the open.
    race::set("copy.direct.before_open", move || {
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&s2, &target).unwrap();
    });
    let plan = plan_copy(&[t.path().join("src/a.txt")], &dst).unwrap();
    let r = run_copy(&plan, &CopyOptions { direct: true, ..opts(CollisionPolicy::Overwrite) }, &mut Quiet);
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"SENTINEL", "the link's target is never written");
    assert_eq!(r.state, OpState::Failed, "{r:?}");
}

// ------------------------------------------------------------------------------------- B4

#[test]
fn a_source_vanishing_mid_move_gives_a_truthful_partial_report() {
    let _h = Hooks;
    let t = TempDir::new("hostile-move-vanish");
    let a = t.file("src/a.txt", b"A");
    let b = t.file("src/b.txt", b"B");
    let c = t.file("src/c.txt", b"C");
    let dst = t.dir("dst");
    std::fs::write(dst.join("b.txt"), b"old b").unwrap(); // b collides: its source is examined
    let journal = t.dir("journal");
    let b2 = b.clone();
    let mut once = true;
    race::set("move.item_done", move || {
        if std::mem::take(&mut once) {
            std::fs::remove_file(&b2).unwrap(); // after a.txt moved, b.txt disappears
        }
    });
    let o = CopyOptions { journal_dir: Some(journal.clone()), ..opts(CollisionPolicy::Overwrite) };
    let r = run_move(&[a, b, c], &dst, &o, &mut Quiet).expect("items already moved: a report, not an error");
    assert_eq!(r.state, OpState::Partial, "{r:?}");
    assert_eq!(r.copied, 2, "a and c moved");
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].0.ends_with("b.txt"));
    assert_eq!(std::fs::read(dst.join("c.txt")).unwrap(), b"C");
    assert_eq!(std::fs::read(dst.join("b.txt")).unwrap(), b"old b");
    assert!(raw_names(&journal).is_empty(), "the operation ended: its journal is closed");
}

// ------------------------------------------------------------------------------------- B5

#[test]
fn rename_on_collision_keeps_non_utf8_names_byte_exact() {
    let t = TempDir::new("hostile-bytes-copy");
    let src = t.dir("src");
    let dst = t.dir("dst");
    let name: &[u8] = b"x\xff\xfe.txt";
    std::fs::write(bytes_name(&src, name), b"new").unwrap();
    std::fs::write(bytes_name(&dst, name), b"old").unwrap();
    let plan = plan_copy(&[bytes_name(&src, name)], &dst).unwrap();
    let r = run_copy(&plan, &opts(CollisionPolicy::Rename), &mut Quiet);
    assert_eq!(r.state, OpState::Completed, "{r:?}");
    assert_eq!(std::fs::read(bytes_name(&dst, b"x\xff\xfe (2).txt")).unwrap(), b"new", "names: {:?}", raw_names(&dst));

    let src2 = t.dir("src2");
    std::fs::write(bytes_name(&src2, name), b"newer").unwrap();
    let plan = plan_copy(&[bytes_name(&src2, name)], &dst).unwrap();
    let r = run_copy(&plan, &opts(CollisionPolicy::RenameExisting), &mut Quiet);
    assert_eq!(r.state, OpState::Completed, "{r:?}");
    assert_eq!(std::fs::read(bytes_name(&dst, name)).unwrap(), b"newer");
    assert_eq!(std::fs::read(bytes_name(&dst, b"x\xff\xfe (old).txt")).unwrap(), b"old", "names: {:?}", raw_names(&dst));
}

#[test]
fn trash_keeps_non_utf8_names_byte_exact() {
    let t = TempDir::new("hostile-bytes-trash");
    let w = t.dir("w");
    let name: &[u8] = b"n\xff.txt";
    std::fs::write(bytes_name(&w, name), b"1").unwrap();
    let home_trash = t.path().join("Trash");
    let r = trash(&[bytes_name(&w, name)], &home_trash, None);
    assert_eq!(r.state, OpState::Completed, "{r:?}");
    assert_eq!(raw_names(&home_trash.join("files")), vec![name.to_vec()]);
    // A second item of the same name gets `.2` before the extension, still byte-exact.
    std::fs::write(bytes_name(&w, name), b"2").unwrap();
    let r = trash(&[bytes_name(&w, name)], &home_trash, None);
    assert_eq!(r.state, OpState::Completed, "{r:?}");
    // `raw_names` sorts by bytes: `.2` comes before `.t`.
    assert_eq!(raw_names(&home_trash.join("files")), vec![b"n\xff.2.txt".to_vec(), name.to_vec()]);
    let info = raw_names(&home_trash.join("info"));
    assert!(info.contains(&b"n\xff.2.txt.trashinfo".to_vec()), "{info:?}");
}

// ------------------------------------------------------------------------------------- B3

#[test]
fn a_safe_overwrite_never_writes_through_a_swapped_in_symlink() {
    let _h = Hooks;
    let t = TempDir::new("hostile-publish-link");
    t.file("src/a.txt", b"new content");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a.txt"), b"old").unwrap();
    let sentinel = t.file("outside/sentinel.txt", b"SENTINEL");
    let (target, s2) = (dst.join("a.txt"), sentinel.clone());
    // After the collision check, before the staged copy is published over the target.
    race::set("copy.before_publish", move || {
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&s2, &target).unwrap();
    });
    let plan = plan_copy(&[t.path().join("src/a.txt")], &dst).unwrap();
    let _ = run_copy(&plan, &opts(CollisionPolicy::Overwrite), &mut Quiet);
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"SENTINEL", "the link's target is never written");
    assert!(std::fs::symlink_metadata(t.path().join("outside")).unwrap().is_dir());
}
