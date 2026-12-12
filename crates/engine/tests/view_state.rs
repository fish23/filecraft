//! FC.10 step 2d (engine): the rest of the per-tab view state (FC-VIEW-01/02/03, FC-SET-02):
//! the view mode lives in the tab, columns/filter/mode survive a restart, row height and icon
//! size are validated settings, and colouring by type is a validated list of rules.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn ok(e: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(e, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

/// An engine with its own config and state directories, both panels on the fixture.
fn engine(t: &TempDir) -> Engine {
    let mut e = Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state")));
    for side in ["left", "right"] {
        ok(&mut e, "nav.goto", json!({"target": {"panel": side}, "location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}}));
    }
    e
}

fn fixture() -> TempDir {
    let t = TempDir::new("view-state");
    t.file("d/a.txt", b"x");
    t.file("d/b.zip", b"x");
    t.dir("d/sub");
    t
}

fn tab(e: &mut Engine, side: &str) -> Value {
    let v = ok(e, "session.inspect", json!({}));
    let p = &v["panels"][usize::from(side == "right")];
    p["tabs"][p["active_tab"].as_u64().unwrap() as usize].clone()
}

#[test]
fn the_view_mode_is_per_tab_and_a_new_tab_inherits_it() {
    let t = fixture();
    let mut e = engine(&t);
    assert_eq!(tab(&mut e, "left")["mode"], "full");
    ok(&mut e, "view.mode_set", json!({"target": {"panel": "left"}, "mode": "brief"}));
    assert_eq!(tab(&mut e, "left")["mode"], "brief");
    assert_eq!(tab(&mut e, "right")["mode"], "full", "the other panel keeps its mode");
    ok(&mut e, "tab.open", json!({"target": {"panel": "left"}}));
    assert_eq!(tab(&mut e, "left")["mode"], "brief", "a new tab starts like the one it was opened from");
    ok(&mut e, "view.mode_set", json!({"target": {"panel": "left"}, "mode": "list"}));
    ok(&mut e, "tab.activate", json!({"target": {"panel": "left"}, "index": 0}));
    assert_eq!(tab(&mut e, "left")["mode"], "brief", "modes are independent per tab");
    for bad in ["", "Full", "quick", "grid"] {
        let v = run(&mut e, "view.mode_set", json!({"target": {"panel": "left"}, "mode": bad}));
        assert_eq!(code(&v), "invalid_params", "{bad}: {v}");
    }
    for good in ["full", "brief", "list", "custom", "tree", "thumbnails"] {
        ok(&mut e, "view.mode_set", json!({"target": {"panel": "left"}, "mode": good}));
        assert_eq!(tab(&mut e, "left")["mode"], good);
    }
}

#[test]
fn columns_filter_and_mode_survive_a_restart() {
    let t = fixture();
    let mut e = engine(&t);
    ok(&mut e, "view.mode_set", json!({"target": {"panel": "left"}, "mode": "custom"}));
    ok(&mut e, "view.columns_set", json!({"target": {"panel": "left"}, "columns": [{"key": "size", "width": 90}, {"key": "name"}]}));
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "mask": "*.txt", "kind": "file"}));
    let before = tab(&mut e, "left");
    ok(&mut e, "session.save", json!({}));
    drop(e);
    let mut e = engine(&t);
    ok(&mut e, "session.restore", json!({}));
    let after = tab(&mut e, "left");
    for key in ["mode", "columns", "filter"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert_eq!(after["columns"][0], json!({"key": "size", "visible": true, "width": 90}));
}

#[test]
fn a_damaged_session_entry_falls_back_to_the_defaults() {
    let t = fixture();
    let dir = t.path().join("d");
    t.file(
        "state/session.json",
        json!({"schema": 1, "active_panel": "left", "panels": [{"active_tab": 0, "tabs": [{
            "location": {"kind": "local", "path": dir.to_str().unwrap()},
            "mode": "hologram",
            "columns": [{"key": "size", "width": 1_000_000}, {"key": "nope"}, {"key": "name", "visible": false}],
            "filter": {"masks": ["a/b"], "extensions": [7], "kind": "socket"},
        }]}]})
        .to_string()
        .as_bytes(),
    );
    let mut e = engine(&t);
    ok(&mut e, "session.restore", json!({}));
    let v = tab(&mut e, "left");
    assert_eq!(v["mode"], "full");
    assert_eq!(v["filter"]["active"], false, "{v}");
    assert_eq!(v["columns"][0]["key"], "name", "the default order: {v}");
    assert_eq!(v["columns"].as_array().unwrap().len(), 5);
}

#[test]
fn the_default_columns_of_new_tabs_are_a_setting() {
    let t = fixture();
    let mut e = engine(&t);
    ok(&mut e, "settings.set", json!({"key": "view.columns", "value": [{"key": "name"}, {"key": "size", "width": 80}]}));
    let v = run(&mut e, "settings.set", json!({"key": "view.columns", "value": [{"key": "size", "width": 3}]}));
    assert_eq!(code(&v), "invalid_params");
    drop(e);
    let mut e = engine(&t);
    let cols = tab(&mut e, "left")["columns"].clone();
    assert_eq!(cols[1], json!({"key": "size", "visible": true, "width": 80}), "{cols}");
    assert_eq!(cols[2]["visible"], false, "columns not listed are hidden: {cols}");
}

#[test]
fn density_is_validated_and_persisted() {
    let t = fixture();
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "view.density_set", json!({})), json!({"row_height": 30, "icon_size": 22, "thumbnail_size": 128}));
    let v = ok(&mut e, "view.density_set", json!({"row_height": 44, "icon_size": 32}));
    assert_eq!(v, json!({"row_height": 44, "icon_size": 32, "thumbnail_size": 128}));
    for bad in [
        json!({"row_height": 17}),
        json!({"row_height": 97}),
        json!({"icon_size": 11}),
        json!({"icon_size": 65}),
        json!({"thumbnail_size": 47}),
        json!({"thumbnail_size": 513}),
        json!({"row_height": 40, "icon_size": 1}),
    ] {
        let r = run(&mut e, "view.density_set", bad.clone());
        assert_eq!(code(&r), "invalid_params", "{bad}");
    }
    assert_eq!(ok(&mut e, "view.density_set", json!({}))["row_height"], 44, "a refused call changes nothing");
    drop(e);
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "view.density_set", json!({}))["row_height"], 44, "kept for the next start");
}

#[test]
fn colouring_by_type_is_optional_validated_and_persisted() {
    let t = fixture();
    let mut e = engine(&t);
    let v = ok(&mut e, "view.colors_set", json!({}));
    assert_eq!(v["enabled"], false, "optional (FC-VIEW-03): off until switched on");
    assert!(v["rules"].as_array().unwrap().len() >= 3, "a ready-made rule set: {v}");
    let rules = json!([{"extensions": ["zip"], "color": "warn"}, {"mask": "*.tx?", "color": "#12ab9F"}, {"kind": "dir", "color": "accent"}]);
    let v = ok(&mut e, "view.colors_set", json!({"enabled": true, "rules": rules.clone()}));
    assert_eq!(v, json!({"enabled": true, "rules": rules}));
    for bad in [
        json!({"rules": [{"color": "warn"}]}),
        json!({"rules": [{"extensions": ["zip"]}]}),
        json!({"rules": [{"extensions": ["zip"], "color": "magenta-ish"}]}),
        json!({"rules": [{"extensions": ["zip"], "color": "#12345"}]}),
        json!({"rules": [{"extensions": [], "color": "warn"}]}),
        json!({"rules": [{"mask": "a/b", "color": "warn"}]}),
        json!({"rules": [{"kind": "socket", "color": "warn"}]}),
        json!({"rules": [{"kind": "dir", "mask": "*", "color": "warn"}]}),
        json!({"rules": "all"}),
    ] {
        let r = run(&mut e, "view.colors_set", bad.clone());
        assert_eq!(code(&r), "invalid_params", "{bad}: {r}");
    }
    drop(e);
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "view.colors_set", json!({}))["enabled"], true);
}
