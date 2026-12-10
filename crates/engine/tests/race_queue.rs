//! AT-FC-AP-04B for the operation queue (review B11, D-32): the policy is checked when an
//! operation is submitted, but the operation runs later in a worker. A directory swapped for a
//! symlink in between must not redirect the worker outside the root. The swap happens at the
//! fault point `queue.job_start` (global hook: this binary holds a single test).
#![cfg(target_os = "linux")]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_ops::race;
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn loc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

#[test]
fn a_queued_copy_never_writes_outside_when_the_destination_is_swapped_before_it_starts() {
    let t = TempDir::new("race-queue");
    let root = t.dir("r");
    t.file("r/src/x.txt", b"X");
    t.dir("r/out");
    let outside = t.dir("o/out");
    let a: Vec<std::ffi::OsString> =
        vec!["--root".into(), root.clone().into(), "--read-root".into(), "src".into(), "--write-root".into(), "out".into()];
    let (args, _) = AccessArgs::extract(a).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Local).unwrap().unwrap();
    let mut e = Engine::new(Context::desktop().with_access(Arc::new(policy)));
    let (at, to) = (root.join("out"), outside.clone());
    race::set_global("queue.job_start", move || {
        std::fs::rename(&at, at.with_extension("orig")).unwrap();
        std::os::unix::fs::symlink(&to, &at).unwrap();
    });
    let r = run(&mut e, "file.copy", json!({"sources": [loc("/src/x.txt")], "dest": loc("/out"), "on_collision": "fail"}));
    assert_eq!(r["status"], "ok", "{r}");
    let id = r["data"]["operation_id"].as_u64().unwrap();
    let start = Instant::now();
    loop {
        let _ = e.pump();
        let s = run(&mut e, "operation.status", json!({"id": id}));
        let state = s["data"]["state"].as_str().unwrap_or_default().to_owned();
        if ["completed", "failed", "partial", "cancelled"].contains(&state.as_str()) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "operation did not finish: {s}");
        std::thread::sleep(Duration::from_millis(5));
    }
    race::clear_global();
    let written: Vec<_> = std::fs::read_dir(Path::new(&outside)).unwrap().collect();
    assert!(written.is_empty(), "the worker wrote outside the root");
}
