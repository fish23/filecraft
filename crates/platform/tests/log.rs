//! FC-SET-03: the local log is private, bounded, and never in the program's way.

#![cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use filecraft_platform::log::{Level, Log};
use filecraft_testkit::TempDir;

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

#[test]
fn it_rotates_and_stays_small_and_private() {
    let t = TempDir::new("log");
    let dir = t.path().join("state/log");
    let log = Log::with_size(&dir, Some(Level::Info), 2000);
    for i in 0..400 {
        log.write(Level::Info, format_args!("line {i}"));
    }
    assert_eq!(names(&dir), ["filecraft.log", "filecraft.log.1", "filecraft.log.2", "filecraft.log.3"]);
    for n in names(&dir) {
        let m = std::fs::metadata(dir.join(&n)).unwrap();
        assert!(m.len() < 2200, "{n}: {}", m.len());
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(std::fs::read_to_string(log.path()).unwrap().ends_with("line 399\n"));
}

#[test]
fn levels_repeats_and_control_characters() {
    let t = TempDir::new("log-level");
    let log = Log::new(t.path(), Some(Level::Warn));
    log.write(Level::Info, "no");
    log.write(Level::Error, "one\ntwo\x1b[31m");
    for _ in 0..50 {
        log.write(Level::Warn, "again");
    }
    let text = std::fs::read_to_string(log.path()).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.lines().next().unwrap().ends_with("one two [31m") && text.contains("Z ERROR ["));
    log.set_level(None);
    log.write(Level::Error, "off");
    assert!(!std::fs::read_to_string(log.path()).unwrap().contains("off"));
    log.set_level(Some(Level::Debug));
    log.write(Level::Debug, "x".repeat(10_000));
    assert!(std::fs::metadata(log.path()).unwrap().len() < 1000, "a line has a limit");
}

#[test]
fn a_bad_place_is_ignored() {
    let t = TempDir::new("log-bad");
    // A directory where the file should be, a link, a pipe nobody reads, no directory at all.
    std::fs::create_dir(t.path().join("filecraft.log")).unwrap();
    Log::new(t.path(), Some(Level::Info)).write(Level::Error, "x");
    let victim = t.file("victim", b"keep");
    let linked = t.dir("linked");
    std::os::unix::fs::symlink(&victim, linked.join("filecraft.log")).unwrap();
    Log::new(&linked, Some(Level::Info)).write(Level::Error, "x");
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    let pipe = t.dir("pipe");
    assert!(std::process::Command::new("mkfifo").arg(pipe.join("filecraft.log")).status().unwrap().success());
    Log::new(&pipe, Some(Level::Info)).write(Level::Error, "x");
    Log::new(&t.path().join("victim/log"), Some(Level::Info)).write(Level::Error, "x");
}
