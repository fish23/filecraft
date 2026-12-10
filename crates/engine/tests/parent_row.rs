//! FC.04 rest: the `..` row of a panel (TC). Engine-owned like the cursor (FC-ARC-10), so the
//! GUI and a later TUI behave the same; listings for CLI/MCP never contain it.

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

fn tab(e: &mut Engine) -> Value {
    ok(e, "session.inspect", json!({}))["panels"][0]["tabs"][0].clone()
}

fn fixture() -> (TempDir, Engine) {
    let t = TempDir::new("parentrow");
    t.file("d/a.txt", b"a");
    t.file("d/sub/x", b"x");
    let mut e = Engine::new(Context::headless_cli().with_parent_row(true));
    ok(&mut e, "nav.goto", json!({"location": loc(&t.path().join("d"))}));
    (t, e)
}

#[test]
fn rows_start_with_the_parent_and_the_cursor_reaches_it() {
    let (_t, mut e) = fixture();
    let rows: Vec<String> = e.session().panels[0].tabs[0].rows(true).iter().map(|r| r.name.display_lossy()).collect();
    assert_eq!(rows, ["..", "sub", "a.txt"]);
    ok(&mut e, "cursor.move", json!({"to": "first"}));
    assert_eq!(tab(&mut e)["cursor"], "..");
    ok(&mut e, "cursor.move", json!({"by": 1}));
    assert_eq!(tab(&mut e)["cursor"], "sub");
    ok(&mut e, "cursor.move", json!({"by": -5}));
    assert_eq!(tab(&mut e)["cursor"], "..");
    ok(&mut e, "cursor.set", json!({"name": "sub"}));
    ok(&mut e, "cursor.set", json!({"name": ".."}));
    assert_eq!(tab(&mut e)["cursor"], "..");
}

#[test]
fn enter_on_the_parent_row_goes_up_with_the_cursor_on_where_we_came_from() {
    let (t, mut e) = fixture();
    ok(&mut e, "cursor.set", json!({"name": ".."}));
    ok(&mut e, "nav.enter", json!({}));
    let tb = tab(&mut e);
    assert_eq!(tb["location"]["path"], t.path().to_str().unwrap());
    assert_eq!(tb["cursor"], "d");
}

#[test]
fn the_parent_row_is_never_selected_nor_a_source() {
    let (t, mut e) = fixture();
    ok(&mut e, "cursor.set", json!({"name": ".."}));
    ok(&mut e, "selection.toggle", json!({"name": ".."}));
    assert_eq!(tab(&mut e)["selection_count"], 0, "toggling `..` does nothing");
    ok(&mut e, "selection.all", json!({}));
    assert_eq!(tab(&mut e)["selection_count"], 2, "select all takes real entries only");
    ok(&mut e, "selection.clear", json!({}));
    ok(&mut e, "panel.focus", json!({"panel": "right"}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(t.path())}));
    ok(&mut e, "panel.focus", json!({"panel": "left"}));
    let v = run(&mut e, "file.copy", json!({}));
    assert_eq!(v["error"]["code"], "invalid_params", "the cursor on `..` is not something to copy: {v}");
    let v = run(&mut e, "file.trash", json!({}));
    assert_eq!(v["error"]["code"], "invalid_params", "nor to trash: {v}");
}

#[test]
fn listings_for_automation_never_contain_it_and_the_top_has_none() {
    let (_t, mut e) = fixture();
    let names: Vec<Value> = ok(&mut e, "nav.list", json!({}))["entries"].as_array().unwrap().iter().map(|x| x["name"].clone()).collect();
    assert_eq!(names, [json!("sub"), json!("a.txt")]);
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": "/"}}));
    let rows = e.session().panels[0].tabs[0].rows(true);
    assert!(rows.iter().all(|r| r.name.as_bytes() != b".."), "no parent row at /");
    let v = run(&mut e, "cursor.set", json!({"name": ".."}));
    assert_eq!(v["error"]["code"], "not_found");
}

#[test]
fn without_the_option_there_is_no_parent_row() {
    let t = TempDir::new("noparentrow");
    t.file("d/a.txt", b"a");
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"location": loc(&t.path().join("d"))}));
    ok(&mut e, "cursor.move", json!({"to": "first"}));
    assert_eq!(tab(&mut e)["cursor"], "a.txt");
    assert_eq!(run(&mut e, "cursor.set", json!({"name": ".."}))["error"]["code"], "not_found");
}

#[test]
fn a_refresh_keeps_the_cursor_on_the_parent_row() {
    let (t, mut e) = fixture();
    ok(&mut e, "cursor.set", json!({"name": ".."}));
    t.file("d/new.txt", b"n");
    ok(&mut e, "nav.refresh", json!({}));
    assert_eq!(tab(&mut e)["cursor"], "..");
}
