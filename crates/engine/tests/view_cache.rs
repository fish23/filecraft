//! FC-ECO-01/02: the filtered and sorted view of a listing is built when the listing or the view
//! changes, not for every cursor move, page or lookup. (Found by the FC.11 benchmark: with
//! 100 000 entries one cursor step took about half a second.)
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine, view_builds};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn ok(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    let v: Value = serde_json::from_str(&e.execute_json(&req)).unwrap();
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn names(e: &mut Engine) -> Vec<String> {
    ok(e, "nav.list", json!({}))["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn moving_and_paging_reuse_the_view_and_every_change_rebuilds_it() {
    let t = TempDir::new("view-cache");
    for i in 0..300 {
        t.file(format!("d/f{i:03}.txt"), vec![0u8; 300 - i].as_slice());
    }
    t.file("d/.hidden", b"");
    let dir = t.path().join("d");
    let mut e = Engine::new(Context::headless_cli());
    // D-41 shows hidden entries by default; this test counts the view without `.hidden`.
    ok(&mut e, "view.hidden_set", json!({"show": false}));
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": dir.to_str().unwrap()}}));
    assert_eq!(names(&mut e)[0], "f000.txt");

    let before = view_builds();
    for i in 0..50 {
        ok(&mut e, "cursor.move", json!({"by": 1}));
        ok(&mut e, "nav.list", json!({"offset": i, "limit": 20}));
    }
    assert!(view_builds() - before <= 1, "{} builds for 100 reads", view_builds() - before);

    // Each change shows at once.
    ok(&mut e, "view.sort_set", json!({"key": "size"}));
    assert_eq!(names(&mut e)[0], "f299.txt");
    ok(&mut e, "view.hidden_set", json!({"show": true}));
    assert!(names(&mut e).contains(&".hidden".to_owned()));
    ok(&mut e, "view.filter_set", json!({"mask": "f00*"}));
    assert_eq!(names(&mut e).len(), 10);
    ok(&mut e, "view.filter_set", json!({}));
    ok(&mut e, "view.hidden_set", json!({"show": false}));
    ok(&mut e, "view.sort_set", json!({"key": "name"}));
    std::fs::write(dir.join("a-new.txt"), b"x").unwrap();
    ok(&mut e, "nav.refresh", json!({}));
    assert_eq!(names(&mut e)[0], "a-new.txt");
}
