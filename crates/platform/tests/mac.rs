//! The macOS backend: what differs from Linux.
#![cfg(target_os = "macos")]

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use filecraft_model::{ErrorCode, RawPath};
use filecraft_platform::{Confinement, DirHandle, WatchEvent, WatchId, Watcher, mounts, path_to_raw, system_trash};
use filecraft_testkit::TempDir;

fn watcher() -> (Watcher, Receiver<WatchEvent>) {
    let (tx, rx) = channel();
    (Watcher::new(move |e| tx.send(e).unwrap_or_default()).unwrap(), rx)
}

fn told(rx: &Receiver<WatchEvent>, id: WatchId) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if rx.recv_timeout(Duration::from_millis(100)) == Ok(WatchEvent::Changed(id)) {
            return true;
        }
    }
    false
}

#[test]
fn changes_and_the_end_of_a_directory_are_told() {
    let t = TempDir::new("mac-watch");
    let deep = t.dir("a/b/c");
    let (w, rx) = watcher();
    let id = w.watch(&path_to_raw(&deep)).unwrap();
    assert!(told(&rx, id), "a new watch says so once: nothing between two streams is lost");
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    std::fs::write(deep.join("new"), "x").unwrap();
    assert!(told(&rx, id), "a new file");
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    std::fs::remove_dir_all(t.path().join("a/b")).unwrap();
    assert!(told(&rx, id), "the directory went away with the one above it");
    w.unwatch(id);
    assert_eq!(w.usage(), (0, 0));
}

#[test]
fn restricted_sessions_are_refused() {
    assert_eq!(Confinement::snapshot().unwrap_err().code, ErrorCode::UnsupportedContext);
}

#[test]
fn the_system_volume_is_a_place_one_can_write_to() {
    let m = mounts();
    assert!(m.iter().any(|m| m.path == path_to_raw("/".as_ref()) && m.filesystem == "apfs" && !m.read_only && !m.remote), "{m:?}");
}

#[test]
fn trash_moves_only_the_entry_itself() {
    let t = TempDir::new("mac-trash");
    let kept = t.file("kept", b"x");
    let name = format!("filecraft-trash-test-{}", std::process::id());
    std::os::unix::fs::symlink(&kept, t.path().join(&name)).unwrap();
    system_trash(&t.path().join(&name)).unwrap();
    let dir = DirHandle::open(&path_to_raw(t.path())).unwrap();
    assert!(!dir.exists(&RawPath::from_bytes(name.clone().into_bytes())), "moved away");
    assert!(kept.exists(), "the target of a link stays");
    assert_eq!(system_trash(&t.path().join("missing")).unwrap_err().code, ErrorCode::TrashUnavailable);
    if let Some(home) = std::env::var_os("HOME") {
        let _ = std::fs::remove_file(std::path::Path::new(&home).join(".Trash").join(name));
    }
}
