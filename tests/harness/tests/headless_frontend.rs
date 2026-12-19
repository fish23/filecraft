//! AT-FC-ARC-10 (f), AT-FC-ARC-02: a headless frontend completes a navigation scenario using
//! only the command catalog and JSON responses.

use filecraft_engine::Context;
use filecraft_testkit::TempDir;
use filecraft_tests::HeadlessFrontend;
use serde_json::json;

#[test]
fn two_panel_navigation_scenario_through_json_only() {
    let t = TempDir::new("scenario");
    t.file("docs/readme.md", b"# hi");
    t.file("docs/notes2.txt", b"2");
    t.file("docs/notes10.txt", b"10");
    t.dir("photos/2026");
    let root = t.path().to_str().unwrap();

    let mut f = HeadlessFrontend::new(Context::headless_cli());
    let commands = f.ok("list_commands", json!({}));
    assert!(commands["commands"].as_array().unwrap().iter().any(|c| c["id"] == "nav.goto" && c["available"] == true));

    f.ok("nav.goto", json!({"target": {"panel": "left"}, "location": {"kind": "local", "path": root}}));
    f.ok("nav.goto", json!({"target": {"panel": "right"}, "location": {"kind": "local", "path": format!("{root}/photos")}}));
    f.ok("cursor.set", json!({"target": {"panel": "left"}, "name": "docs"}));
    f.ok("nav.enter", json!({"target": {"panel": "left"}}));
    let list = f.ok("nav.list", json!({"target": {"panel": "left"}}));
    let names: Vec<_> = list["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["notes2.txt", "notes10.txt", "readme.md"]);
    f.ok("selection.all", json!({"target": {"panel": "left"}}));
    f.ok("panel.focus", json!({"panel": "right"}));
    f.ok("nav.parent", json!({}));

    let s = f.ok("session.inspect", json!({}));
    assert_eq!(s["active_panel"], "right");
    assert_eq!(s["panels"][0]["tabs"][0]["selection_count"], 3);
    assert_eq!(s["panels"][1]["tabs"][0]["location"]["path"], root);
    assert_eq!(s["panels"][1]["tabs"][0]["cursor"], "photos");

    // Every command of the catalogue is implemented by now; one that cannot do its work says so.
    let r = f.send("sandbox.create", json!({}));
    assert_eq!(r["status"], "error");
    assert_eq!(r["error"]["code"], "invalid_params");
    let all = f.ok("list_commands", json!({}));
    assert!(all["commands"].as_array().unwrap().iter().all(|c| c["implemented"] == true));
    assert!(f.transcript.len() >= 10);
}
