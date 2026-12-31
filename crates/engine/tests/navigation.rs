//! AT-FC-PNL-01/05, AT-FC-VIEW-03, AT-FC-MOD-03, AT-CMD-nav.*, panel.*, tab.*, selection.*,
//! cursor.*, view.sort_set, view.hidden_set, session.inspect: engine-owned session state driven
//! only through the command catalog (FC-ARC-10).

use std::os::unix::ffi::OsStrExt;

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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn names(list: &Value) -> Vec<String> {
    list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().map(str::to_owned).unwrap_or_else(|| format!("hex:{}", e["name_bytes_hex"].as_str().unwrap())))
        .collect()
}

/// An engine whose panels hide dotfiles: these tests describe the mechanics with the pre-D-41 view
/// (D-41 shows hidden entries by default, `hidden_default.rs`).
fn classic() -> Engine {
    let mut e = Engine::new(Context::headless_cli());
    for panel in ["left", "right"] {
        ok(&mut e, "view.hidden_set", json!({"target": {"panel": panel}, "show": false}));
    }
    e
}

/// A name that is not UTF-8, where the file system takes one (APFS does not).
const RAW: &[u8] = if cfg!(target_os = "macos") { b"raw!" } else { b"raw\xff" };
const RAW_SHOWN: &str = if cfg!(target_os = "macos") { "raw!" } else { "hex:726177ff" };

fn fixture() -> TempDir {
    let t = TempDir::new("nav");
    for f in ["file10.txt", "file2.txt", "File1.txt", "zeta", ".hidden"] {
        t.file(f, b"x");
    }
    t.dir("sub/deeper");
    t.dir("Alpha");
    std::fs::write(t.path().join(std::ffi::OsStr::from_bytes(RAW)), b"").unwrap();
    t
}

#[test]
fn goto_lists_naturally_sorted_dirs_first_and_hides_dotfiles() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(t.path())}));
    let list = ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}));
    assert_eq!(names(&list), ["Alpha", "sub", "File1.txt", "file2.txt", "file10.txt", RAW_SHOWN, "zeta"]);
    assert_eq!(list["total"], 7);
    ok(&mut e, "view.hidden_set", json!({"target": {"panel": "left"}, "show": true}));
    let list = ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}));
    assert_eq!(names(&list)[2], ".hidden");
}

#[test]
fn sort_by_name_descending_and_by_size() {
    let t = TempDir::new("sort");
    t.file("small", b"1");
    t.file("big", &[0u8; 100]);
    t.file("mid", &[0u8; 10]);
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "view.sort_set", json!({"key": "size", "descending": true}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({}))), ["big", "mid", "small"]);
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({}))), ["small", "mid", "big"]);
    assert_eq!(code(&run(&mut e, "view.sort_set", json!({"key": "colour"}))), "invalid_params");
}

#[test]
fn list_is_paginated() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    let page = ok(&mut e, "nav.list", json!({"offset": 2, "limit": 3}));
    assert_eq!(names(&page), ["File1.txt", "file2.txt", "file10.txt"]);
    assert_eq!(page["total"], 7);
    assert_eq!(code(&run(&mut e, "nav.list", json!({"limit": 100000}))), "invalid_params");
}

#[test]
fn enter_parent_restores_the_cursor_and_history_branches() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "cursor.set", json!({"name": "sub"}));
    ok(&mut e, "nav.enter", json!({}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["location"], loc(&t.path().join("sub")));
    ok(&mut e, "nav.parent", json!({}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["cursor"], "sub", "cursor returns to the directory we came from");
    ok(&mut e, "nav.back", json!({}));
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["location"], loc(&t.path().join("sub")));
    ok(&mut e, "nav.goto", json!({"location": loc(&t.path().join("Alpha"))}));
    assert_eq!(code(&run(&mut e, "nav.forward", json!({}))), "invalid_params", "goto after back drops the forward branch");
    ok(&mut e, "nav.back", json!({}));
    ok(&mut e, "nav.forward", json!({}));
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["location"], loc(&t.path().join("Alpha")));
}

#[test]
fn failed_navigation_leaves_the_tab_unchanged() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    let before = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("missing"))}))), "not_found");
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("zeta"))}))), "not_a_directory");
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": {"kind": "local"}}))), "invalid_params");
    assert_eq!(ok(&mut e, "session.inspect", json!({})), before);
}

#[test]
fn refresh_sees_external_changes_and_keeps_cursor_by_name() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "cursor.set", json!({"name": "zeta"}));
    let g1 = ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["generation"].as_u64().unwrap();
    t.file("aaa-new", b"");
    ok(&mut e, "nav.refresh", json!({}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert!(s["panels"][0]["tabs"][0]["generation"].as_u64().unwrap() > g1);
    assert_eq!(s["panels"][0]["tabs"][0]["cursor"], "zeta");
    assert!(names(&ok(&mut e, "nav.list", json!({}))).contains(&"aaa-new".to_owned()));
    std::fs::remove_file(t.path().join("zeta")).unwrap();
    ok(&mut e, "nav.refresh", json!({}));
    // Gone: the cursor moves to the entry that was above it, not back to the top.
    let cursor = &ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["cursor"];
    let shown = cursor.as_str().map_or_else(|| format!("hex:{}", cursor["name_bytes_hex"].as_str().unwrap()), str::to_owned);
    assert_eq!(shown, RAW_SHOWN);
}

#[test]
fn panels_are_independent_and_can_swap() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(t.path())}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&t.path().join("sub"))}));
    ok(&mut e, "panel.focus", json!({"panel": "right"}));
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["active_panel"], "right");
    assert_eq!(names(&ok(&mut e, "nav.list", json!({}))), ["deeper"], "no target = active panel");
    ok(&mut e, "panel.swap", json!({}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["location"], loc(&t.path().join("sub")));
    assert_eq!(s["panels"][1]["tabs"][0]["location"], loc(t.path()));
    assert_eq!(code(&run(&mut e, "panel.focus", json!({"panel": "middle"}))), "invalid_params");
}

#[test]
fn tabs_open_activate_and_close_but_never_the_last_one() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "tab.open", json!({"location": loc(&t.path().join("Alpha"))}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"].as_array().unwrap().len(), 2);
    assert_eq!(s["panels"][0]["active_tab"], 1);
    ok(&mut e, "tab.activate", json!({"index": 0}));
    assert_eq!(names(&ok(&mut e, "nav.list", json!({})))[0], "Alpha");
    ok(&mut e, "tab.close", json!({"index": 0}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(code(&run(&mut e, "tab.close", json!({"index": 0}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "tab.activate", json!({"index": 5}))), "invalid_params");
}

#[test]
fn selection_is_separate_from_the_cursor() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "selection.toggle", json!({"name": "zeta"}));
    ok(&mut e, "selection.toggle", if RAW_SHOWN.starts_with("hex:") { json!({"name_bytes_hex": "726177ff"}) } else { json!({"name": RAW_SHOWN}) });
    let sel = |e: &mut Engine| ok(e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["selection_count"].as_u64().unwrap();
    assert_eq!(sel(&mut e), 2);
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["cursor"], Value::Null);
    ok(&mut e, "selection.invert", json!({}));
    assert_eq!(sel(&mut e), 5, "visible entries only: hidden files are not selected");
    ok(&mut e, "selection.clear", json!({}));
    assert_eq!(sel(&mut e), 0);
    ok(&mut e, "selection.all", json!({}));
    assert_eq!(sel(&mut e), 7);
    assert_eq!(code(&run(&mut e, "selection.toggle", json!({"name": "nope"}))), "not_found");
}

#[test]
fn cursor_moves_within_bounds() {
    let t = fixture();
    let mut e = classic();
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    let cur = |e: &mut Engine| ok(e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["cursor"].clone();
    ok(&mut e, "cursor.move", json!({"to": "first"}));
    assert_eq!(cur(&mut e), "Alpha");
    ok(&mut e, "cursor.move", json!({"by": -5}));
    assert_eq!(cur(&mut e), "Alpha");
    ok(&mut e, "cursor.move", json!({"by": 2}));
    assert_eq!(cur(&mut e), "File1.txt");
    ok(&mut e, "cursor.move", json!({"to": "last"}));
    assert_eq!(cur(&mut e), "zeta");
    ok(&mut e, "cursor.move", json!({"by": 3}));
    assert_eq!(cur(&mut e), "zeta");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_roots_confine_navigation() {
    // Review P4: automation is an access policy; its paths are virtual (`/` is the root).
    let t = fixture();
    let root = t.path().join("sub");
    let mut e = Engine::new(automation(&root, &["--read-root", "*"]));
    let vloc = |p: &str| json!({"kind": "local", "path": p});
    ok(&mut e, "nav.goto", json!({"location": vloc("/")}));
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": vloc("/..")}))), "invalid_params");
    ok(&mut e, "nav.parent", json!({})); // at `/` Parent does nothing
    assert_eq!(e.session().to_json()["panels"][0]["tabs"][0]["location"]["path"], root.to_str().unwrap());
    std::os::unix::fs::symlink(t.path(), root.join("escape")).unwrap();
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": vloc("/escape")}))), "policy_denied");
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}

/// D-39 (Alt+O, Alt+I): `nav.enter {into}` opens the directory under the cursor of `target` in
/// the panel `into` (the active panel stays where it is); `nav.goto {cursor}` puts the cursor of
/// the target panel on a name.
#[test]
fn enter_into_the_other_panel_and_goto_with_a_cursor_d39() {
    let t = fixture();
    let mut e = classic();
    let left = json!({"panel": "left"});
    let right = json!({"panel": "right"});
    ok(&mut e, "nav.goto", json!({"target": left, "location": loc(t.path())}));
    ok(&mut e, "cursor.set", json!({"target": left, "name": "sub"}));
    ok(&mut e, "nav.enter", json!({"target": left, "into": right}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["location"], loc(t.path()), "the source panel stays");
    assert_eq!(s["panels"][0]["tabs"][0]["cursor"], "sub");
    assert_eq!(s["panels"][1]["tabs"][0]["location"], loc(&t.path().join("sub")));

    ok(&mut e, "nav.goto", json!({"target": right, "location": loc(t.path()), "cursor": "zeta"}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][1]["tabs"][0]["location"], loc(t.path()));
    assert_eq!(s["panels"][1]["tabs"][0]["cursor"], "zeta");

    // A plain file is not opened into the other panel.
    ok(&mut e, "cursor.set", json!({"target": left, "name": "zeta"}));
    assert_eq!(code(&run(&mut e, "nav.enter", json!({"target": left, "into": right}))), "invalid_params");
}
