//! Review P2 / B6 / B9 (D-32): what leaves the engine names places as structured locations,
//! never as text. Reports list failed sources as `Location`s (byte-exact, virtual in a
//! restricted session); errors carry their place as `subject`; no message reveals a host path
//! outside the session (the configuration directory included).
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn vloc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

fn policy(root: &std::path::Path, kind: LaunchKind, extra: &[&str]) -> Arc<AccessPolicy> {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = AccessArgs::extract(a).unwrap();
    Arc::new(AccessPolicy::resolve(&args, root, kind).unwrap().unwrap())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn failed_sources_are_byte_exact_locations() {
    let t = TempDir::new("bnd-bytes");
    let src = t.dir("src");
    t.fifo(std::path::Path::new("src").join(OsStr::from_bytes(b"p\xff")));
    let out = t.dir("out");
    let mut e = Engine::new(Context::headless_cli());
    let r = run(
        &mut e,
        "archive.pack",
        json!({"sources": [{"kind": "local", "path": src.to_str().unwrap()}], "dest": {"kind": "local", "path": out.to_str().unwrap()}, "name": "a.zip"}),
    );
    assert_eq!(r["status"], "ok", "{r}");
    let failed = &r["data"]["failed"][0]["source"];
    assert_eq!(failed["kind"], "local", "a location, not text: {failed}");
    let want = [src.as_os_str().as_bytes(), b"/p\xff"].concat();
    assert_eq!(failed["path_bytes_hex"], hex(&want), "byte-exact: {failed}");
}

#[test]
fn a_restricted_session_reports_failures_as_virtual_locations() {
    let t = TempDir::new("bnd-virtual");
    let root = t.dir("r");
    t.fifo("r/src/pipe");
    t.dir("r/out");
    let mut e = Engine::new(Context::headless_cli().with_access(policy(&root, LaunchKind::Local, &[])));
    let r = run(&mut e, "archive.pack", json!({"sources": [vloc("/src")], "dest": vloc("/out"), "name": "a.zip"}));
    assert_eq!(r["status"], "ok", "{r}");
    assert_eq!(r["data"]["failed"][0]["source"], vloc("/src/pipe"), "{r}");
}

#[test]
fn errors_carry_their_place_as_a_subject() {
    let t = TempDir::new("bnd-subject");
    let root = t.dir("r");
    t.file("r/src/x.txt", b"new");
    t.file("r/out/x.txt", b"old");
    let mut e = Engine::new(Context::headless_cli().with_access(policy(&root, LaunchKind::Local, &[])));
    let r = run(&mut e, "file.copy", json!({"sources": [vloc("/src/x.txt")], "dest": vloc("/out"), "on_collision": "fail"}));
    let err = &r["data"]["failed"][0]["error"];
    assert_eq!(err["code"], "already_exists", "{r}");
    assert_eq!(err["subject"], vloc("/out/x.txt"), "the colliding target, as a virtual location: {r}");
    assert!(!err["message"].as_str().unwrap().contains('/'), "the message itself carries no path: {err}");
}

#[test]
fn a_notice_never_reveals_the_configuration_directory() {
    let t = TempDir::new("bnd-config");
    let root = t.dir("r");
    let config = t.dir("zz-canary-config");
    std::fs::write(config.join("settings.json"), b"{ not json").unwrap();
    let ctx = Context::automation(policy(&root, LaunchKind::Automation, &["--read-root", "*"])).unwrap().with_config_dir(config.clone());
    let mut e = Engine::new(ctx);
    let events = e.pump();
    let text = serde_json::to_string(&events).unwrap();
    assert!(!events.is_empty(), "the corrupt settings are reported");
    assert!(!text.contains("zz-canary-config"), "the configuration path left the session: {text}");
}
