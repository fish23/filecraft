//! Review P3 / B10 (D-32): every implemented command declares its parameters (FC-QA-01). The
//! engine checks them before the handler runs, the same for every frontend: an unknown or
//! misspelt parameter is `invalid_params` and nothing happens (a typo in `dest` must not copy to
//! the other panel), and `list_commands` publishes the schema (for MCP `tools/list`, FC.09).

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

#[test]
fn a_misspelt_parameter_is_refused_and_nothing_happens() {
    let t = TempDir::new("schema-typo");
    let src = t.file("left/a.txt", b"A");
    let right = t.dir("right");
    let intended = t.dir("intended");
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(src.parent().unwrap())}))), "<ok>");
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&right)}))), "<ok>");
    let r = run(&mut e, "file.copy", json!({"sources": [loc(&src)], "dset": loc(&intended)}));
    assert_eq!(code(&r), "invalid_params", "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("dset"), "the message names the parameter: {r}");
    assert_eq!(std::fs::read_dir(&right).unwrap().count(), 0, "nothing was copied to the other panel");
    assert_eq!(std::fs::read_dir(&intended).unwrap().count(), 0);
}

#[test]
fn unknown_parameters_are_refused_for_every_kind_of_command() {
    let mut e = Engine::new(Context::headless_cli());
    for (cmd, params) in [
        ("session.inspect", json!({"verbose": true})),
        ("panel.swap", json!({"panel": "left"})),
        ("operation.list", json!({"all": true})),
        ("nav.list", json!({"limit": 5, "page": 2})),
        ("settings.get", json!({"key": "theme", "default": 1})),
        ("selection.clear", json!({"target": {"panel": "left", "tabb": 0}})),
    ] {
        assert_eq!(code(&run(&mut e, cmd, params.clone())), "invalid_params", "{cmd} {params}");
    }
}

#[test]
fn parameter_types_are_checked_before_the_handler() {
    let mut e = Engine::new(Context::headless_cli());
    for (cmd, params) in [
        ("file.delete", json!({"sources": [], "confirm": "yes"})),
        ("nav.list", json!({"limit": -1})),
        ("nav.goto", json!({"location": "/tmp"})),
        ("file.copy", json!({"sources": {"kind": "local", "path": "/tmp"}})),
        ("tab.activate", json!({"index": "1"})),
    ] {
        assert_eq!(code(&run(&mut e, cmd, params.clone())), "invalid_params", "{cmd} {params}");
    }
}

#[test]
fn list_commands_publishes_the_schema_of_every_implemented_command() {
    let mut e = Engine::new(Context::headless_cli());
    let v = run(&mut e, "list_commands", json!({}));
    let cmds = v["data"]["commands"].as_array().unwrap();
    for c in cmds.iter().filter(|c| c["implemented"] == true) {
        let params = c["params"].as_array().unwrap_or_else(|| panic!("{} has no parameter schema: {c}", c["id"]));
        for p in params {
            assert!(p["name"].is_string() && p["type"].is_string() && p["required"].is_boolean(), "{}: {p}", c["id"]);
        }
    }
    let copy = cmds.iter().find(|c| c["id"] == "file.copy").unwrap();
    let direct = copy["params"].as_array().unwrap().iter().find(|p| p["name"] == "direct").unwrap();
    assert_eq!(direct["human_only"], true, "FC-FS-09 direct writes are for a human user only");
    let goto = cmds.iter().find(|c| c["id"] == "nav.goto").unwrap();
    let location = goto["params"].as_array().unwrap().iter().find(|p| p["name"] == "location").unwrap();
    assert_eq!((location["type"].as_str(), location["required"].as_bool()), (Some("location"), Some(true)));
}
