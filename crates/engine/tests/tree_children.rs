//! FC.10 step 2c: `tree.children` (FC-VIEW-01 Tree): the sub-directories of one location, for
//! the tree view of the panels. Directories only (no symlinks, so a tree cannot loop), natural
//! order, hidden ones on request, errors like any listing.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn children(e: &mut Engine, path: &std::path::Path, extra: Value) -> Value {
    let mut p = json!({"location": {"kind": "local", "path": path.to_str().unwrap()}});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(e, "tree.children", p)
}

fn names(v: &Value) -> Vec<String> {
    v["data"]["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn lists_directories_only_in_natural_order() {
    let t = TempDir::new("tree-children");
    for d in ["dir10", "dir2", "Alpha", ".hidden", "real"] {
        t.dir(d);
    }
    t.file("file.txt", b"x");
    std::os::unix::fs::symlink(t.path().join("real"), t.path().join("link")).unwrap();
    let mut e = Engine::new(Context::headless_cli());
    let v = children(&mut e, t.path(), json!({}));
    assert_eq!(v["status"], "ok", "{v}");
    assert_eq!(names(&v), ["Alpha", "dir2", "dir10", "real"], "no files, no symlinks, no hidden, natural order");
    let v = children(&mut e, t.path(), json!({"hidden": true}));
    assert_eq!(names(&v), [".hidden", "Alpha", "dir2", "dir10", "real"]);
    assert_eq!(v["data"]["truncated"], false);
}

#[test]
fn errors_are_the_listings_errors() {
    let t = TempDir::new("tree-children-err");
    t.file("f", b"x");
    let mut e = Engine::new(Context::headless_cli());
    let v = children(&mut e, &t.path().join("missing"), json!({}));
    assert_eq!(v["error"]["code"], "not_found", "{v}");
    let v = children(&mut e, &t.path().join("f"), json!({}));
    assert_eq!(v["error"]["code"], "not_a_directory", "{v}");
    let v = run(&mut e, "tree.children", json!({}));
    assert_eq!(v["error"]["code"], "invalid_params");
}

#[test]
fn a_huge_directory_is_cut_and_says_so() {
    let t = TempDir::new("tree-children-big");
    for i in 0..30 {
        t.dir(&format!("d{i:02}"));
    }
    let mut e = Engine::new(Context::headless_cli());
    let v = children(&mut e, t.path(), json!({"limit": 10}));
    assert_eq!(names(&v).len(), 10);
    assert_eq!(v["data"]["truncated"], true);
    assert_eq!(v["data"]["total"], 30);
}
