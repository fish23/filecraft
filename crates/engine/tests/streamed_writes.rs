//! FC-FILE-02: a streamed write that does not end well. Whatever happens (the process dies, the
//! disk fills up, the caller never comes back), the target is the old file or the whole new one
//! and no staging file stays behind.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn engine(base: &Path) -> Engine {
    Engine::new(Context::headless_cli().with_journal_dir(base.join("journal")))
}

fn begin(e: &mut Engine, target: &Path, mode: &str) -> String {
    ok(e, "file.write_begin", json!({"location": loc(target), "mode": mode}))["handle"].as_str().unwrap().to_owned()
}

const CHILD: &str = "FC_WRITE_CHILD";

#[test]
#[ignore = "child process of these tests"]
fn write_child() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let (scenario, base) = spec.split_once('|').unwrap();
    let base = PathBuf::from(base);
    let target = base.join("d/f.txt");
    match scenario {
        "chunks" => {
            let mut e = engine(&base);
            let h = begin(&mut e, &target, "overwrite");
            ok(&mut e, "file.write_chunk", json!({"handle": h, "text": "half of the ne"}));
            std::process::abort();
        }
        "commit" => {
            let mut e = engine(&base);
            let h = begin(&mut e, &target, "overwrite");
            ok(&mut e, "file.write_chunk", json!({"handle": h, "text": "the new text"}));
            run(&mut e, "file.write_commit", json!({"handle": h}));
        }
        // `base` is a tiny disk here.
        "full" => {
            std::fs::create_dir(base.join("d")).unwrap();
            std::fs::write(&target, "old").unwrap();
            let mut e = Engine::new(Context::headless_cli());
            let h = begin(&mut e, &target, "overwrite");
            let chunk = "x".repeat(100 << 10);
            let mut written = 0;
            let failed = loop {
                let v = run(&mut e, "file.write_chunk", json!({"handle": h, "text": chunk}));
                if v["status"] != "ok" {
                    break v;
                }
                written += 1;
                assert!(written < 100, "the disk never filled up");
            };
            assert_eq!(code(&failed), "no_space", "{failed}");
            // The partial block must never be published: the write is over.
            assert_eq!(code(&run(&mut e, "file.write_commit", json!({"handle": h}))), "not_found");
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
            assert_eq!(names(&base.join("d")), ["f.txt"], "and its space is free again");
            // The same in one call.
            let v = run(&mut e, "file.write", json!({"location": loc(&base.join("d/g")), "text": "y".repeat(400 << 10)}));
            assert_eq!(code(&v), "no_space", "{v}");
            assert_eq!(names(&base.join("d")), ["f.txt"]);
            ok(&mut e, "file.write", json!({"location": loc(&base.join("d/g")), "text": "fits"}));
        }
        _ => unreachable!(),
    }
}

fn crash(scenario: &str, base: &Path, at: &str) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["write_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{scenario}|{}", base.display()))
        .env("FILECRAFT_CRASH_AT", at)
        .status()
        .unwrap();
    assert!(!status.success(), "the child must die at {at}");
}

#[test]
fn a_kill_between_chunks_keeps_the_old_file_and_recovery_cleans_up() {
    let t = TempDir::new("write-kill");
    t.file("d/f.txt", b"old");
    crash("chunks", t.path(), "");
    assert_eq!(std::fs::read(t.path().join("d/f.txt")).unwrap(), b"old");
    assert_eq!(names(&t.path().join("d")).len(), 2, "the crash left a staging file");
    let r = ok(&mut engine(t.path()), "operation.recover", json!({}));
    assert_eq!(r["reports"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(names(&t.path().join("d")), ["f.txt"]);
    assert_eq!(ok(&mut engine(t.path()), "operation.recover", json!({}))["reports"], json!([]), "once");
}

#[test]
fn a_kill_during_commit_leaves_the_old_or_the_whole_new_file() {
    for (at, left) in [("write.synced", "old"), ("write.published", "the new text")] {
        let t = TempDir::new("write-commit");
        t.file("d/f.txt", b"old");
        crash("commit", t.path(), at);
        assert_eq!(std::fs::read_to_string(t.path().join("d/f.txt")).unwrap(), left, "{at}");
        ok(&mut engine(t.path()), "operation.recover", json!({}));
        assert_eq!(names(&t.path().join("d")), ["f.txt"], "{at}");
        assert_eq!(std::fs::read_to_string(t.path().join("d/f.txt")).unwrap(), left, "{at}: recovery changes nothing");
        assert!(names(&t.path().join("journal")).is_empty(), "{at}");
    }
}

#[test]
fn recovery_does_not_touch_a_write_still_open_elsewhere() {
    let t = TempDir::new("write-live");
    t.dir("d");
    let mut writer = engine(t.path());
    let h = begin(&mut writer, &t.path().join("d/new"), "create");
    ok(&mut writer, "file.write_chunk", json!({"handle": h, "text": "a"}));
    assert_eq!(ok(&mut engine(t.path()), "operation.recover", json!({}))["reports"], json!([]));
    ok(&mut writer, "file.write_commit", json!({"handle": h}));
    assert_eq!(names(&t.path().join("d")), ["new"]);
    assert!(names(&t.path().join("journal")).is_empty(), "nothing to recover after a commit");
}

#[test]
fn a_full_disk_ends_the_write_and_publishes_nothing() {
    let t = TempDir::new("write-full");
    let exe = std::env::current_exe().unwrap();
    let script = format!(
        "mount -t tmpfs -o size=300k fc {} && exec {} write_child --exact --ignored --nocapture --test-threads=1",
        t.path().display(),
        exe.display()
    );
    let out = Command::new("unshare")
        .args(["-rm", "sh", "-c", &script])
        .env(CHILD, format!("full|{}", t.path().display()))
        .output()
        .expect("unshare is needed for the ENOSPC tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}

#[test]
fn an_abandoned_write_ends_by_itself() {
    let t = TempDir::new("write-idle");
    t.dir("d");
    let mut e = engine(t.path());
    e.set_write_idle(Duration::from_millis(150));
    let (idle, used) = (begin(&mut e, &t.path().join("d/idle"), "create"), begin(&mut e, &t.path().join("d/used"), "create"));
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(50));
        ok(&mut e, "file.write_chunk", json!({"handle": used, "text": "."}));
    }
    assert_eq!(code(&run(&mut e, "file.write_chunk", json!({"handle": idle, "text": "late"}))), "not_found");
    assert_eq!(names(&t.path().join("d")).len(), 1, "only the staging file of the one in use");
    ok(&mut e, "file.write_commit", json!({"handle": used}));
    assert_eq!(names(&t.path().join("d")), ["used"]);
    // The end of the session ends what is still open.
    begin(&mut e, &t.path().join("d/open"), "create");
    drop(e);
    assert_eq!(names(&t.path().join("d")), ["used"]);
    assert!(names(&t.path().join("journal")).is_empty());
}

#[test]
fn a_chunk_out_of_order_is_refused() {
    let t = TempDir::new("write-offset");
    let mut e = engine(t.path());
    let h = begin(&mut e, &t.path().join("f"), "create");
    ok(&mut e, "file.write_chunk", json!({"handle": h, "offset": 0, "text": "abc"}));
    let twice = run(&mut e, "file.write_chunk", json!({"handle": h, "offset": 0, "text": "abc"}));
    assert_eq!(code(&twice), "invalid_params", "a repeated block is not written twice: {twice}");
    ok(&mut e, "file.write_chunk", json!({"handle": h, "offset": 3, "text": "def"}));
    ok(&mut e, "file.write_commit", json!({"handle": h}));
    assert_eq!(std::fs::read(t.path().join("f")).unwrap(), b"abcdef");
}
