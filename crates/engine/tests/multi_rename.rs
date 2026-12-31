//! FC-REN-01/02, FC-MCP-04 through the catalog: preview with a token, apply, undo, stale plans.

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

fn names(t: &TempDir) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(t.path().join("d")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    n.sort();
    n
}

#[test]
fn preview_apply_and_undo_like_total_commander() {
    let t = TempDir::new("mren");
    for n in ["vac-1.xls", "vac-2.xls", "other.txt"] {
        t.file(format!("d/{n}"), n.as_bytes());
    }
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}}));
    ok(&mut e, "selection.toggle", json!({"name": "vac-1.xls"}));
    ok(&mut e, "selection.toggle", json!({"name": "vac-2.xls"}));
    let p = ok(&mut e, "rename.preview", json!({"spec": {"search": "vac", "replace": "vacation", "name_mask": "[N]_[C]"}}));
    assert_eq!(p["rows"][0]["new"], "vacation-1_1.xls", "{p}");
    assert_eq!(p["rows"][1]["new"], "vacation-2_2.xls");
    assert_eq!(names(&t), ["other.txt", "vac-1.xls", "vac-2.xls"], "preview changes nothing");
    let r = ok(&mut e, "rename.apply", json!({"token": p["token"]}));
    assert_eq!(r["renamed"].as_array().unwrap().len(), 2);
    assert_eq!(names(&t), ["other.txt", "vacation-1_1.xls", "vacation-2_2.xls"]);
    assert_eq!(run(&mut e, "rename.apply", json!({"token": p["token"]}))["error"]["code"], "stale_generation", "a token works once");
    ok(&mut e, "rename.apply", json!({"undo": true}));
    assert_eq!(names(&t), ["other.txt", "vac-1.xls", "vac-2.xls"], "undo restores the names");
}

#[test]
fn collisions_are_shown_and_skipped() {
    let t = TempDir::new("mrencoll");
    for n in ["a.txt", "b.txt", "taken.txt"] {
        t.file(format!("d/{n}"), b"x");
    }
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}}));
    let p = ok(&mut e, "rename.preview", json!({"names": ["a.txt", "b.txt"], "spec": {"name_mask": "taken"}}));
    assert_eq!(p["valid"], 0);
    assert_eq!(p["rows"][0]["error"]["code"], "already_exists");
    let p = ok(&mut e, "rename.preview", json!({"names": ["a.txt"], "spec": {"search": "(", "replace": "x"}}));
    assert_eq!(p["rows"][0]["new"], "a.txt", "plain text: `(` is just a character");
    assert_eq!(run(&mut e, "rename.preview", json!({"names": ["a.txt"], "spec": {"search": "(", "regex": true}}))["error"]["code"], "invalid_params");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_previews_and_applies_only_with_write_access() {
    let t = TempDir::new("mrenauto");
    t.file("d/a.txt", b"x");
    let mut e = Engine::new(automation(t.path(), &["--read-root", "*"]));
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": "/d"}}));
    let p = ok(&mut e, "rename.preview", json!({"names": ["a.txt"], "spec": {"case": "upper"}}));
    assert_eq!(p["rows"][0]["new"], "A.TXT");
    assert_eq!(run(&mut e, "rename.apply", json!({"token": p["token"]}))["error"]["code"], "policy_denied", "read-only policy");
    let mut e = Engine::new(automation(t.path(), &["--write-root", "d"]));
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": "/d"}}));
    let p = ok(&mut e, "rename.preview", json!({"names": ["a.txt"], "spec": {"case": "upper"}}));
    ok(&mut e, "rename.apply", json!({"token": p["token"]}));
    assert!(t.path().join("d/A.TXT").exists());
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
