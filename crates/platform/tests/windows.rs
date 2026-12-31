//! The Windows backend through the interface the rest of FileCraft uses.
#![cfg(windows)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use filecraft_model::{EntryKind, ErrorCode, RawPath};
use filecraft_platform::{DirHandle, WatchEvent, Watcher, find_program, local_time_zone, mounts, path_to_raw, raw_to_path, same_dir};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let p = std::env::temp_dir().join(format!("filecraft-platform-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Temp(p)
    }

    fn dir(&self) -> DirHandle {
        DirHandle::open(&path_to_raw(&self.0)).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn raw(s: &str) -> RawPath {
    RawPath::from_bytes(s.as_bytes().to_vec())
}

#[test]
fn paths_go_there_and_back() {
    for (windows, own) in [(r"C:\", "/C:"), (r"C:\Users\Žofie", "/C:/Users/Žofie"), (r"\\nas\data\a b", "/UNC/nas/data/a b")] {
        assert_eq!(path_to_raw(Path::new(windows)), raw(own));
        assert_eq!(raw_to_path(&raw(own)), Path::new(windows), "{own}");
    }
    assert_eq!(raw_to_path(&raw("/C:/a/nul")), Path::new(r"\\?\C:\a\nul"));
    assert_eq!(raw_to_path(&raw("name.txt")), Path::new("name.txt"));
    assert_eq!(path_to_raw(Path::new(r"a\b")), raw("a/b"));
}

#[test]
fn the_root_lists_the_drives() {
    let root = DirHandle::open(&raw("/")).unwrap();
    assert!(root.list().unwrap().iter().any(|e| e.name == raw("C:") && e.kind == EntryKind::Dir));
    assert!(root.open_dir_nofollow(&raw("C:")).unwrap().list().unwrap().iter().any(|e| e.name == raw("Windows")));
    assert_eq!(root.create_dir(&raw("x"), 0o755).unwrap_err().code, ErrorCode::PermissionDenied);
    assert!(mounts().iter().any(|m| m.path == raw("/C:") && !m.read_only));
}

#[test]
fn a_file_is_published_whole_or_not_at_all() {
    let t = Temp::new("publish");
    let dir = t.dir();
    let name = raw("Žluťoučký kůň.txt");
    dir.publish(&name, None, 0o644, &mut |f| f.write_all(b"one").map_err(|e| filecraft_platform::io_error(&e, "write")), &mut || Ok(())).unwrap();
    let again = dir.publish(&name, None, 0o644, &mut |_| Ok(()), &mut || Ok(())).unwrap_err();
    assert_eq!(again.code, ErrorCode::AlreadyExists);
    let examined = dir.entry(&name).unwrap().identity.unwrap();
    dir.publish(&name, Some(examined), 0o644, &mut |f| f.write_all(b"two").map_err(|e| filecraft_platform::io_error(&e, "write")), &mut || Ok(()))
        .unwrap();
    let mut text = String::new();
    dir.open_file(&name).unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "two");
    let stale = dir.publish(&name, Some(examined), 0o644, &mut |_| Ok(()), &mut || Ok(())).unwrap_err();
    assert_eq!(stale.code, ErrorCode::StaleGeneration);
    assert_eq!(dir.list().unwrap().len(), 1, "no staging file is left");
}

#[test]
fn trees_are_removed_and_errors_have_their_codes() {
    let t = Temp::new("tree");
    std::fs::create_dir_all(t.0.join("a").join("b")).unwrap();
    std::fs::write(t.0.join("a").join("b").join("f"), "x").unwrap();
    let dir = t.dir();
    assert!(!dir.remove_empty_dir(&raw("a")).unwrap());
    dir.remove_tree(&raw("a")).unwrap();
    assert!(!dir.exists(&raw("a")));
    assert_eq!(dir.open_dir_nofollow(&raw("a")).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(dir.open_file(&raw("x:y")).unwrap_err().code, ErrorCode::InvalidParams);
    assert_eq!(dir.create_file(&raw("con.txt"), 0o644).unwrap_err().code, ErrorCode::InvalidParams);
    dir.create_file(&raw("f"), 0o644).unwrap();
    assert_eq!(dir.open_dir_nofollow(&raw("f")).unwrap_err().code, ErrorCode::NotADirectory);
    assert_eq!(dir.create_file(&raw("F"), 0o644).unwrap_err().code, ErrorCode::AlreadyExists);
}

#[test]
fn changes_in_a_directory_are_told() {
    let t = Temp::new("watch");
    let (tx, rx) = channel();
    let watcher = Watcher::new(move |e| tx.send(e).unwrap_or_default()).unwrap();
    let id = watcher.watch(&path_to_raw(&t.0)).unwrap();
    assert_eq!(watcher.watch(&path_to_raw(&t.0)).unwrap(), id);
    assert_eq!(watcher.usage(), (1, 2));
    std::fs::write(t.0.join("new"), "x").unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), WatchEvent::Changed(id));
    watcher.unwatch(id);
    watcher.unwatch(id);
    assert_eq!(watcher.usage(), (0, 0));
}

#[test]
fn programs_zone_and_same_directory() {
    let cmd = find_program("cmd").unwrap();
    assert!(cmd.is_file(), "{cmd:?}");
    assert!(find_program("no such program").is_none());
    assert!(same_dir(Path::new(r"C:\Windows"), Path::new(r"c:\windows\.")));
    assert!(!same_dir(Path::new(r"C:\Windows"), Path::new(r"C:\")));
    // The offset is a multiple of a quarter of an hour everywhere.
    assert_eq!(local_time_zone().offset_at(1_800_000_000) % 900, 0);
}
