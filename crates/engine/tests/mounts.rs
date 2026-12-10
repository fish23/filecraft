//! AT-FC-AP-04A, mounts (review step 2, D-32): in a restricted session, mounts that existed when
//! the session started may be crossed; a mount that appears (or is replaced) later is refused.
//! Runs for real in a private mount namespace (`unshare -rm`, as root or in a user namespace):
//! the test re-executes itself there. Without `unshare`/`mount` the test fails as BLOCKED, it
//! never passes silently.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

const CHILD: &str = "FC_MOUNT_CHILD";

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn loc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

fn bind(from: &Path, to: &Path) {
    let st = Command::new("mount").arg("--bind").arg(from).arg(to).status().expect("BLOCKED: no mount(8)");
    assert!(st.success(), "BLOCKED: mount --bind failed");
}

/// Inside the private mount namespace.
#[test]
#[ignore = "child process of mounts_existing_at_start_are_crossed_later_ones_refused"]
fn mount_child() {
    let Ok(base) = std::env::var(CHILD) else { return };
    let base = PathBuf::from(base);
    let root = base.join("r");
    bind(&base.join("m1"), &root.join("pre"));
    let a: Vec<std::ffi::OsString> =
        vec!["--root".into(), root.clone().into(), "--read-root".into(), "*".into(), "--write-root".into(), "out".into()];
    let (args, _) = AccessArgs::extract(a).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Local).unwrap().unwrap();
    let mut e = Engine::new(Context::headless_cli().with_access(Arc::new(policy)));
    // A mount appearing after the session started.
    bind(&base.join("m2"), &root.join("late"));

    let pre = run(&mut e, "nav.goto", json!({"location": loc("/pre")}));
    assert_eq!(pre["status"], "ok", "a mount that existed at start is crossed: {pre}");
    let late = run(&mut e, "nav.goto", json!({"location": loc("/late")}));
    assert_eq!(late["error"]["code"], "policy_denied", "a later mount is refused: {late}");
    let read = run(&mut e, "file.read", json!({"location": loc("/late/secret.txt")}));
    assert_eq!(read["error"]["code"], "policy_denied", "{read}");
    let _ = run(&mut e, "file.copy", json!({"sources": [loc("/late")], "dest": loc("/out")}));
    assert!(!root.join("out/late/secret.txt").exists(), "content behind a later mount was copied");
    let _ = run(&mut e, "file.copy", json!({"sources": [loc("/pre/f.txt")], "dest": loc("/out")}));
    assert_eq!(std::fs::read(root.join("out/f.txt")).unwrap(), b"PRE");
}

#[test]
fn mounts_existing_at_start_are_crossed_later_ones_refused() {
    let t = TempDir::new("mounts");
    t.dir("r/pre");
    t.dir("r/late");
    t.dir("r/out");
    t.file("m1/f.txt", b"PRE");
    t.file("m2/secret.txt", b"LATE");
    let status = Command::new("unshare")
        .arg("-rm")
        .arg(std::env::current_exe().unwrap())
        .args(["mount_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, t.path())
        .status()
        .expect("BLOCKED: no unshare(1)");
    assert!(status.success(), "the mount scenario failed (see the child's output above)");
}
