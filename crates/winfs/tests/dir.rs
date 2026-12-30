//! `Dir` on a real Windows file system.
#![cfg(windows)]

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_winfs::path::from_windows;
use filecraft_winfs::{Dir, Kind, is_link_refused};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let p = std::env::temp_dir().join(format!("filecraft-winfs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }

    fn dir(&self) -> Dir {
        open(&self.0)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(p: &Path) -> Dir {
    Dir::open(&from_windows(&p.as_os_str().encode_wide().collect::<Vec<_>>()).unwrap()).unwrap()
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// A junction needs no privilege, unlike a symbolic link.
fn junction(link: &Path, to: &Path) {
    let done = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(to).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

#[test]
fn a_listing_agrees_with_single_questions() {
    let t = Temp::new("list");
    t.file("a.txt", "hello");
    t.file("Žluťoučký kůň", "");
    fs::create_dir(t.0.join("sub")).unwrap();
    junction(&t.0.join("away"), &std::env::temp_dir());
    let dir = t.dir();
    let mut all = dir.list().unwrap();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<(String, Kind, u64)> = all.iter().map(|e| (String::from_utf16(&e.name).unwrap(), e.info.kind, e.info.size)).collect();
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert!(seen.contains(&("a.txt".into(), Kind::File, 5)));
    assert!(seen.contains(&("Žluťoučký kůň".into(), Kind::File, 0)));
    assert!(seen.iter().any(|(n, k, _)| n == "sub" && *k == Kind::Dir));
    assert!(seen.iter().any(|(n, k, _)| n == "away" && *k == Kind::Link));
    for e in &all {
        let one = dir.entry(&e.name).unwrap().unwrap();
        assert_eq!(
            (one.kind, one.identity, one.attributes),
            (e.info.kind, e.info.identity, e.info.attributes),
            "{:?}",
            String::from_utf16_lossy(&e.name)
        );
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos().cast_signed();
    let modified = dir.entry(&w("a.txt")).unwrap().unwrap().modified_ns;
    assert!((now - modified).abs() < 600_000_000_000, "{modified} is not about now");
    assert_eq!(dir.list().unwrap().len(), 4, "the second listing starts from the beginning again");
}

#[test]
fn many_entries_come_in_several_blocks() {
    let t = Temp::new("many");
    for i in 0..3000 {
        t.file(&format!("a file with a rather long name to fill the buffer {i:05}"), "");
    }
    let mut names: Vec<Vec<u16>> = t.dir().list().unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 3000);
}

#[test]
fn links_are_never_entered_and_can_be_removed() {
    let t = Temp::new("links");
    let outside = Temp::new("links-outside");
    outside.file("precious", "x");
    junction(&t.0.join("j"), &outside.0);
    let dir = t.dir();
    assert!(is_link_refused(&dir.open_dir(&w("j")).unwrap_err()));
    assert!(is_link_refused(&dir.open_file(&w("j")).unwrap_err()));
    let target = String::from_utf16(&dir.read_link(&w("j")).unwrap()).unwrap();
    assert!(target.contains("links-outside"), "{target}");
    assert_eq!(dir.remove_empty_dir(&w("j")).unwrap_err().kind(), ErrorKind::NotADirectory);
    dir.unlink(&w("j")).unwrap();
    assert!(dir.entry(&w("j")).unwrap().is_none());
    assert!(outside.0.join("precious").exists(), "only the link is gone");
}

#[test]
fn an_open_directory_stays_the_same_when_its_path_is_swapped() {
    let t = Temp::new("swap");
    fs::create_dir(t.0.join("d")).unwrap();
    let other = Temp::new("swap-other");
    let d = t.dir().open_dir(&w("d")).unwrap();
    fs::rename(t.0.join("d"), t.0.join("moved")).unwrap();
    junction(&t.0.join("d"), &other.0);
    d.create_file(&w("new")).unwrap().write_all(b"x").unwrap();
    assert!(t.0.join("moved").join("new").exists());
    assert_eq!(fs::read_dir(&other.0).unwrap().count(), 0);
}

#[test]
fn nothing_is_made_over_an_existing_entry() {
    let t = Temp::new("excl");
    t.file("There", "old");
    let dir = t.dir();
    // Another case is the same name here.
    for name in ["There", "there"] {
        assert_eq!(dir.create_file(&w(name)).unwrap_err().kind(), ErrorKind::AlreadyExists, "{name}");
        assert_eq!(dir.create_dir(&w(name)).unwrap_err().kind(), ErrorKind::AlreadyExists, "{name}");
    }
    t.file("source", "new");
    assert_eq!(dir.rename(&w("source"), &dir, &w("there"), false).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert_eq!(dir.link(&w("source"), &dir, &w("there")).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(t.0.join("There")).unwrap(), "old");
    dir.link(&w("source"), &dir, &w("second")).unwrap();
    assert_eq!(dir.entry(&w("source")).unwrap().unwrap().identity, dir.entry(&w("second")).unwrap().unwrap().identity);
    // The same entry in another case is no collision with itself.
    dir.rename(&w("There"), &dir, &w("THERE"), false).unwrap();
    assert!(dir.list().unwrap().iter().any(|e| e.name == w("THERE")));
}

#[test]
fn a_target_somebody_reads_is_replaced_and_removed_at_once() {
    let t = Temp::new("open");
    let dir = t.dir();
    let sharing_all = |p: &Path| fs::OpenOptions::new().read(true).share_mode(7).open(p).unwrap();
    let mut reader = sharing_all(&t.file("target", "old"));
    t.file("stage", "new");
    dir.rename(&w("stage"), &dir, &w("target"), true).unwrap();
    assert_eq!(fs::read_to_string(t.0.join("target")).unwrap(), "new");
    let mut old = String::new();
    reader.read_to_string(&mut old).unwrap();
    assert_eq!(old, "old", "the reader keeps what it opened");

    let _reader = sharing_all(&t.0.join("target"));
    dir.unlink(&w("target")).unwrap();
    assert!(dir.entry(&w("target")).unwrap().is_none(), "the name is free although the file is open");
    dir.create_file(&w("target")).unwrap();
}

#[test]
fn a_file_locked_by_another_program_is_an_error() {
    let t = Temp::new("locked");
    let p = t.file("f", "x");
    let _only_mine = fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
    assert!(t.dir().unlink(&w("f")).is_err());
    assert!(p.exists());
}

#[test]
fn overwriting_needs_the_examined_file() {
    let t = Temp::new("overwrite");
    t.file("f", "one");
    let dir = t.dir();
    let examined = dir.entry(&w("f")).unwrap().unwrap().identity;
    dir.open_for_overwrite(&w("f"), examined).unwrap().unwrap().write_all(b"2").unwrap();
    assert_eq!(fs::read_to_string(t.0.join("f")).unwrap(), "2");
    t.file("other", "three");
    dir.rename(&w("other"), &dir, &w("f"), true).unwrap();
    assert!(dir.open_for_overwrite(&w("f"), examined).unwrap().is_none());
    assert_eq!(fs::read_to_string(t.0.join("f")).unwrap(), "three");
}

#[test]
fn directories_append_time_and_space() {
    let t = Temp::new("dirs");
    let dir = t.dir();
    dir.create_dir(&w("d")).unwrap();
    let d = dir.open_dir(&w("d")).unwrap();
    d.open_append(&w("log")).unwrap().write_all(b"a").unwrap();
    d.open_append(&w("log")).unwrap().write_all(b"b").unwrap();
    assert_eq!(fs::read_to_string(t.0.join("d").join("log")).unwrap(), "ab");
    assert!(!dir.remove_empty_dir(&w("d")).unwrap());
    assert_eq!(dir.unlink(&w("d")).unwrap_err().kind(), ErrorKind::IsADirectory);
    assert_eq!(dir.open_file(&w("d")).unwrap_err().kind(), ErrorKind::IsADirectory);
    assert_eq!(d.open_dir(&w("log")).unwrap_err().kind(), ErrorKind::NotADirectory);
    assert_eq!(dir.open_dir(&w("missing")).unwrap_err().kind(), ErrorKind::NotFound);
    d.unlink(&w("log")).unwrap();
    d.set_modified(1_000_000_000_000_000_000).unwrap();
    assert_eq!(d.info().unwrap().modified_ns, 1_000_000_000_000_000_000);
    d.sync().unwrap();
    assert!(d.can_add_entries());
    drop(d);
    assert!(dir.remove_empty_dir(&w("d")).unwrap());
    let (free, all) = dir.space().unwrap();
    assert!(0 < free && free <= all, "{free} of {all}");
}

#[test]
fn names_with_a_second_meaning_reach_no_file() {
    let t = Temp::new("names");
    t.file("f", "x");
    let dir = t.dir();
    for bad in ["f::$DATA", "f:stream", "..", r"..\f", "a/b", ""] {
        assert_eq!(dir.open_file(&w(bad)).unwrap_err().kind(), ErrorKind::InvalidFilename, "{bad}");
        assert!(dir.create_file(&w(bad)).is_err(), "{bad}");
    }
    for device in ["NUL", "con.txt", "a.", "a "] {
        assert_eq!(dir.create_file(&w(device)).unwrap_err().kind(), ErrorKind::InvalidFilename, "{device}");
        assert_eq!(dir.open_file(&w(device)).unwrap_err().kind(), ErrorKind::NotFound, "{device} is only a missing file");
    }
}

/// What another system left on the disk can be got rid of.
#[test]
fn a_file_named_like_a_device_can_be_renamed() {
    let t = Temp::new("device");
    fs::write(format!(r"\\?\{}\aux.", t.0.display()), "x").unwrap();
    let dir = t.dir();
    assert_eq!(dir.list().unwrap()[0].name, w("aux."));
    dir.rename(&w("aux."), &dir, &w("fine"), false).unwrap();
    assert_eq!(fs::read_to_string(t.0.join("fine")).unwrap(), "x");
}

#[test]
fn paths_longer_than_260_work() {
    let t = Temp::new("long");
    let mut dir = t.dir();
    let name = w(&"x".repeat(100));
    for _ in 0..5 {
        dir.create_dir(&name).unwrap();
        dir = dir.open_dir(&name).unwrap();
    }
    dir.create_file(&w("deep")).unwrap();
    assert_eq!(dir.list().unwrap().len(), 1);
}
