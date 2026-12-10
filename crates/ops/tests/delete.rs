//! AT-FC-FS-06: F8 trash (XDG trash spec) and Shift+F8 permanent delete.
#![cfg(target_os = "linux")]

use std::os::unix::fs::symlink;
use std::path::Path;

use filecraft_model::{ErrorCode, OpState};
use filecraft_ops::{delete_permanently, trash};
use filecraft_testkit::TempDir;

fn info(trash: &Path, name: &str) -> String {
    std::fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap()
}

#[test]
fn trash_moves_into_the_home_trash_with_trashinfo() {
    let t = TempDir::new("trash");
    let home_trash = t.path().join("data/Trash");
    let f = t.file("work/a b%.txt", b"A");
    t.file("work/dir/inner", b"I");
    let r = trash(&[f.clone(), t.path().join("work/dir")], &home_trash, None);
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    assert!(!f.exists());
    assert_eq!(std::fs::read(home_trash.join("files/a b%.txt")).unwrap(), b"A");
    assert!(home_trash.join("files/dir/inner").exists());
    let i = info(&home_trash, "a b%.txt");
    assert!(i.starts_with("[Trash Info]\nPath="));
    assert!(i.contains("a%20b%25.txt"), "path is percent-encoded: {i}");
    assert!(i.contains("DeletionDate="));
}

#[test]
fn equal_names_in_the_trash_get_a_suffix() {
    let t = TempDir::new("trash2");
    let home_trash = t.path().join("Trash");
    for _ in 0..2 {
        let f = t.file("w/x.txt", b"x");
        assert_eq!(trash(&[f], &home_trash, None).state, OpState::Completed);
    }
    assert!(home_trash.join("files/x.txt").exists() && home_trash.join("files/x.2.txt").exists());
    assert!(home_trash.join("info/x.2.txt.trashinfo").exists());
}

#[test]
fn another_filesystem_uses_its_own_topdir_trash() {
    let other = TempDir::new_in(Path::new("/dev/shm"), "xtrash");
    let t = TempDir::new("hometrash");
    let f = other.file("x.bin", b"X");
    let r = trash(std::slice::from_ref(&f), &t.path().join("Trash"), None);
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    let uid = rustix_uid();
    let topdir_trash = Path::new("/dev/shm").join(format!(".Trash-{uid}"));
    let found = std::fs::read_dir(topdir_trash.join("files")).unwrap().any(|e| e.unwrap().file_name() == "x.bin");
    let _ = std::fs::remove_file(topdir_trash.join("files/x.bin"));
    let _ = std::fs::remove_file(topdir_trash.join("info/x.bin.trashinfo"));
    assert!(found, "trashed on its own filesystem, never copied across");
    assert!(!t.path().join("Trash/files/x.bin").exists());
}

fn rustix_uid() -> u32 {
    std::fs::metadata("/proc/self").map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap()
}

#[test]
fn unavailable_trash_never_falls_back_to_deleting() {
    let t = TempDir::new("notrash");
    let blocker = t.file("Trash", b"a file where the trash directory should be");
    let f = t.file("keep.txt", b"K");
    let r = trash(std::slice::from_ref(&f), &blocker, None);
    assert_eq!(r.state, OpState::Failed);
    assert_eq!(r.failed[0].1.code, ErrorCode::TrashUnavailable);
    assert_eq!(std::fs::read(&f).unwrap(), b"K");
}

#[test]
fn permanent_delete_removes_trees_but_never_follows_symlinks() {
    let t = TempDir::new("del");
    let outside = t.file("outside/precious.txt", b"P");
    t.file("victim/sub/a", b"a");
    symlink(t.path().join("outside"), t.path().join("victim/link")).unwrap();
    let single = t.file("single", b"s");
    let r = delete_permanently(&[t.path().join("victim"), single.clone()]);
    assert_eq!(r.state, OpState::Completed);
    assert!(!t.path().join("victim").exists() && !single.exists());
    assert_eq!(std::fs::read(outside).unwrap(), b"P", "the symlink target survives");
}

#[test]
fn trash_deletion_date_is_local_time() {
    // XDG Trash spec: DeletionDate in local time (FC.03 deviation, fixed with FC.04 rest).
    let cet = filecraft_platform::TimeZone::from_posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
    assert_eq!(filecraft_ops::trash_deletion_date(&cet, 1_765_375_620), "2025-12-10T15:07:00");
    assert_eq!(filecraft_ops::trash_deletion_date(&cet, 1_782_907_200), "2026-07-01T14:00:00");
    assert_eq!(filecraft_ops::trash_deletion_date(&filecraft_platform::TimeZone::utc(), 0), "1970-01-01T00:00:00");
}
