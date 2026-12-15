//! D-41: hidden files and directories are shown by default (setting `view.show_hidden`, on by
//! default). New tabs and the start panels take the setting; `view.hidden_set` still switches one tab.
#![cfg(target_os = "linux")]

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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn names(list: &Value) -> Vec<String> {
    list["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect()
}

fn fixture() -> TempDir {
    let t = TempDir::new("hidden-default");
    t.file("data/.profile", b"x");
    t.file("data/visible.txt", b"x");
    t.dir("data/.config");
    t.dir("data/src");
    t
}

fn engine(t: &TempDir) -> Engine {
    Engine::new(Context::headless_cli().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state")))
}

fn listing(e: &mut Engine, panel: &str, t: &TempDir) -> Vec<String> {
    ok(e, "nav.goto", json!({"target": {"panel": panel}, "location": loc(&t.path().join("data"))}));
    names(&ok(e, "nav.list", json!({"target": {"panel": panel}})))
}

#[test]
fn hidden_entries_are_shown_by_default() {
    let t = fixture();
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "view.show_hidden"}))["value"], true, "D-41: on by default");
    assert_eq!(listing(&mut e, "left", &t), [".config", "src", ".profile", "visible.txt"]);
    assert_eq!(listing(&mut e, "right", &t), [".config", "src", ".profile", "visible.txt"]);
    // A new tab too.
    ok(&mut e, "tab.open", json!({"target": {"panel": "left"}}));
    assert_eq!(listing(&mut e, "left", &t), [".config", "src", ".profile", "visible.txt"]);
    // One tab can still hide them.
    ok(&mut e, "view.hidden_set", json!({"target": {"panel": "left"}, "show": false}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}))), ["src", "visible.txt"]);
    assert_eq!(listing(&mut e, "right", &t), [".config", "src", ".profile", "visible.txt"], "the other panel keeps its own");
}

#[test]
fn the_setting_off_hides_them_in_new_tabs_and_at_start() {
    let t = fixture();
    let mut e = engine(&t);
    ok(&mut e, "settings.set", json!({"key": "view.show_hidden", "value": false}));
    assert_eq!(listing(&mut e, "left", &t).len(), 4, "the open tab keeps its switch");
    ok(&mut e, "tab.open", json!({"target": {"panel": "left"}}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}))), ["src", "visible.txt"], "a new tab takes the setting");
    drop(e);
    let mut e = engine(&t);
    assert_eq!(listing(&mut e, "left", &t), ["src", "visible.txt"], "the start panels take the setting");
    assert_eq!(listing(&mut e, "right", &t), ["src", "visible.txt"]);
}

#[test]
fn a_saved_session_keeps_each_tabs_switch_and_old_sessions_take_the_setting() {
    let t = fixture();
    let mut e = engine(&t);
    listing(&mut e, "left", &t);
    listing(&mut e, "right", &t);
    ok(&mut e, "view.hidden_set", json!({"target": {"panel": "right"}, "show": false}));
    ok(&mut e, "session.save", json!({}));
    drop(e);
    let mut e = engine(&t);
    ok(&mut e, "session.restore", json!({}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}))), [".config", "src", ".profile", "visible.txt"]);
    assert_eq!(names(&ok(&mut e, "nav.list", json!({"target": {"panel": "right"}}))), ["src", "visible.txt"]);
    drop(e);
    // A session saved without the switch (older file) gets the setting, not `false`.
    let path = t.path().join("state/session.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for p in 0..2 {
        for tab in doc["panels"][p]["tabs"].as_array_mut().unwrap() {
            tab.as_object_mut().unwrap().remove("show_hidden");
        }
    }
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut e = engine(&t);
    ok(&mut e, "session.restore", json!({}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({"target": {"panel": "right"}}))), [".config", "src", ".profile", "visible.txt"]);
}
