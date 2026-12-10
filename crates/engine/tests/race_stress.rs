//! AT-FC-AP-04B, real TOCTOU stress (review P6, D-32): while a hostile thread keeps swapping a
//! directory of the writable area for a symlink to a directory outside the root and back, a
//! restricted session keeps writing into it (copy, mkdir, file.write, rename, delete, trash).
//! Afterwards nothing outside the root was created, changed or removed. Bounded in time.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn loc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap_or_default()))
        .collect();
    v.sort();
    v
}

#[test]
fn a_hostile_swapping_thread_never_gets_a_write_outside_the_root() {
    let t = TempDir::new("race-stress");
    let root = t.dir("r");
    t.file("r/src/x.txt", b"X");
    t.dir("r/out/sub");
    t.dir("r/out/Trash");
    let outside = t.dir("o");
    t.file("o/keep.txt", b"KEEP");
    let before = snapshot(&outside);
    let a: Vec<std::ffi::OsString> =
        vec!["--root".into(), root.clone().into(), "--read-root".into(), "src".into(), "--write-root".into(), "out".into()];
    let (args, _) = AccessArgs::extract(a).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Local).unwrap().unwrap();
    let mut e = Engine::new(Context::headless_cli().with_access(Arc::new(policy)).with_trash_dir(root.join("out/Trash")));

    let stop = Arc::new(AtomicBool::new(false));
    let (sub, aside, target, flag) = (root.join("out/sub"), root.join("out/sub.real"), outside.clone(), stop.clone());
    let swapper = std::thread::spawn(move || {
        let mut swaps = 0u64;
        while !flag.load(Ordering::Relaxed) {
            if std::fs::rename(&sub, &aside).is_ok() {
                let _ = std::os::unix::fs::symlink(&target, &sub);
                std::thread::yield_now();
                let _ = std::fs::remove_file(&sub);
                let _ = std::fs::rename(&aside, &sub);
                swaps += 1;
            }
        }
        swaps
    });

    let start = Instant::now();
    let mut ops = 0u64;
    let mut i = 0u64;
    while start.elapsed() < Duration::from_millis(1500) {
        i += 1;
        let name = format!("n{i}.txt");
        let _ = run(&mut e, "file.copy", json!({"sources": [loc("/src/x.txt")], "dest": loc("/out/sub"), "on_collision": "overwrite"}));
        let _ = run(&mut e, "file.mkdir", json!({"parent": loc("/out/sub"), "name": format!("d{i}")}));
        let _ = run(&mut e, "file.write", json!({"location": loc(&format!("/out/sub/{name}")), "text": "w"}));
        let _ = run(&mut e, "file.rename", json!({"source": loc(&format!("/out/sub/{name}")), "new_name": format!("r{i}.txt")}));
        let _ = run(&mut e, "file.delete", json!({"sources": [loc("/out/sub/keep.txt")], "confirm": true}));
        let _ = run(&mut e, "file.trash", json!({"sources": [loc(&format!("/out/sub/r{i}.txt"))]}));
        ops += 6;
    }
    stop.store(true, Ordering::Relaxed);
    let swaps = swapper.join().unwrap();
    eprintln!("stress: {ops} operations against {swaps} swaps");
    assert!(swaps > 10 && ops > 10, "the stress did not run (swaps {swaps}, ops {ops})");
    assert_eq!(snapshot(&outside), before, "something outside the root was created, changed or removed");
}
