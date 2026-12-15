//! FC.10 step 2a: per-tab view settings in the engine (FC-VIEW-01/02/03): filters by name mask,
//! extension and type, and the columns of Custom Columns (order, visibility, width), all
//! reachable by CLI/MCP (`view.filter_set`, `view.columns_set`) and independent per tab.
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

fn names(e: &mut Engine, panel: &str) -> Vec<String> {
    let v = ok(e, "nav.list", json!({"target": {"panel": panel}}));
    v["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect()
}

fn engine() -> (Engine, TempDir) {
    let t = TempDir::new("view-filter");
    for f in ["a.txt", "B.TXT", "c.md", "d.log", "e", "file10.txt", "file2.txt", ".hidden.txt"] {
        std::fs::write(t.path().join(f), b"x").unwrap();
    }
    std::fs::create_dir(t.path().join("docs.txt")).unwrap();
    std::fs::create_dir(t.path().join("sub")).unwrap();
    let mut e = Engine::new(Context::desktop().synchronous());
    // D-41 shows hidden entries by default; the filter tests count without `.hidden.txt`.
    for panel in ["left", "right"] {
        ok(&mut e, "view.hidden_set", json!({"target": {"panel": panel}, "show": false}));
    }
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": {"kind": "local", "path": t.path().to_str().unwrap()}}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": {"kind": "local", "path": t.path().to_str().unwrap()}}));
    (e, t)
}

#[test]
fn a_mask_filters_files_and_keeps_directories_to_navigate() {
    let (mut e, _t) = engine();
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "mask": "*.txt"}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub", "a.txt", "B.TXT", "file2.txt", "file10.txt"], "dirs stay, case-insensitive, natural order");
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "mask": "file?.txt;c.*"}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub", "c.md", "file2.txt"], "`?` is one character, `;` separates masks");
    assert_eq!(names(&mut e, "right").len(), 9, "the other panel is not filtered (hidden file stays hidden)");
}

#[test]
fn extension_and_type_combine_and_clear() {
    let (mut e, _t) = engine();
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "extensions": ["MD", "log"]}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub", "c.md", "d.log"]);
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "extensions": ["md", "log"], "kind": "file"}));
    assert_eq!(names(&mut e, "left"), ["c.md", "d.log"], "kind=file hides directories");
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "kind": "dir"}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub"]);
    let v = ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}}));
    assert_eq!(v["active"], false, "no criteria clears the filter");
    assert_eq!(names(&mut e, "left").len(), 10 - 1);
}

#[test]
fn the_filter_is_per_tab_survives_refresh_and_selection_follows_the_view() {
    let (mut e, _t) = engine();
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "mask": "*.md"}));
    ok(&mut e, "nav.refresh", json!({"target": {"panel": "left"}}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub", "c.md"]);
    ok(&mut e, "tab.open", json!({"target": {"panel": "left"}, "location": {"kind": "local", "path": _t.path().to_str().unwrap()}}));
    assert!(names(&mut e, "left").len() > 3, "a new tab has no filter");
    ok(&mut e, "tab.activate", json!({"target": {"panel": "left"}, "index": 0}));
    assert_eq!(names(&mut e, "left"), ["docs.txt", "sub", "c.md"], "the first tab kept its filter");
    ok(&mut e, "tab.activate", json!({"target": {"panel": "left"}, "index": 1}));
    ok(&mut e, "view.filter_set", json!({"target": {"panel": "left"}, "mask": "*.md"}));
    ok(&mut e, "selection.all", json!({"target": {"panel": "left"}}));
    let sel = ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][1]["selection_count"].as_u64();
    assert_eq!(sel, Some(3), "select all takes the filtered view only");
}

#[test]
fn bad_filters_are_refused() {
    let (mut e, _t) = engine();
    for bad in [
        json!({"target": {"panel": "left"}, "kind": "socket"}),
        json!({"target": {"panel": "left"}, "mask": 5}),
        json!({"target": {"panel": "left"}, "extensions": "txt"}),
        json!({"target": {"panel": "left"}, "extensions": ["a/b"]}),
        json!({"target": {"panel": "left"}, "mask": "a".repeat(5000)}),
        json!({"target": {"panel": "left"}, "mask": "a/b"}),
    ] {
        assert_eq!(code(&run(&mut e, "view.filter_set", bad.clone())), "invalid_params", "{bad}");
    }
}

#[test]
fn columns_have_order_visibility_and_width() {
    let (mut e, _t) = engine();
    let v = ok(&mut e, "view.columns_set", json!({"target": {"panel": "left"}}));
    let keys: Vec<&str> = v["columns"].as_array().unwrap().iter().map(|c| c["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["name", "extension", "size", "modified", "permissions"], "the default columns, in order");
    let v = ok(
        &mut e,
        "view.columns_set",
        json!({"target": {"panel": "left"}, "columns": [
            {"key": "size", "width": 90}, {"key": "name", "width": 300}, {"key": "permissions", "visible": false}, {"key": "modified", "width": 160}
        ]}),
    );
    let cols = v["columns"].as_array().unwrap();
    let keys: Vec<&str> = cols.iter().map(|c| c["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["size", "name", "permissions", "modified", "extension"], "listed first, in that order; the rest follow, hidden");
    assert_eq!(cols[2]["visible"], false);
    assert_eq!(cols[4]["visible"], false, "a column that was not listed is hidden, not lost");
    assert_eq!(cols[1]["width"], 300);
    let left = ok(&mut e, "view.columns_set", json!({"target": {"panel": "left"}}));
    assert_eq!(left["columns"], v["columns"], "no `columns` reads the current set");
    let right = ok(&mut e, "view.columns_set", json!({"target": {"panel": "right"}}));
    assert_eq!(right["columns"][0]["key"], "name", "per panel");
}

#[test]
fn bad_columns_are_refused() {
    let (mut e, _t) = engine();
    for bad in [
        json!({"target": {"panel": "left"}, "columns": [{"key": "colour"}]}),
        json!({"target": {"panel": "left"}, "columns": [{"key": "name"}, {"key": "name"}]}),
        json!({"target": {"panel": "left"}, "columns": [{"key": "name", "width": 3}]}),
        json!({"target": {"panel": "left"}, "columns": [{"key": "name", "width": 100000}]}),
        json!({"target": {"panel": "left"}, "columns": [{"key": "name", "visible": false}]}),
        json!({"target": {"panel": "left"}, "columns": "name"}),
    ] {
        assert_eq!(code(&run(&mut e, "view.columns_set", bad.clone())), "invalid_params", "{bad}");
    }
}
