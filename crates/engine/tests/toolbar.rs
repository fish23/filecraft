//! FC.10 step 4c (engine): the configurable toolbar is a validated setting (FC-UX-01).
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

#[test]
fn the_toolbar_is_stored_and_checked() {
    let t = TempDir::new("toolbar");
    let ctx = || Context::desktop().synchronous().with_config_dir(t.path().join("config"));
    let mut e = Engine::new(ctx());
    assert_eq!(e.setting("toolbar"), Some(json!([])), "none by default");
    let v = run(&mut e, "toolbar.configure", json!({"items": ["refresh", "copy"]}));
    assert_eq!(v["status"], "ok", "{v}");
    assert_eq!(Engine::new(ctx()).setting("toolbar"), Some(json!(["refresh", "copy"])));
    let too_many: Vec<String> = (0..33).map(|i| format!("a{i}")).collect();
    for items in [json!("refresh"), json!([1]), json!(["a b"]), json!(["copy", "copy"]), json!(too_many), json!([""])] {
        let v = run(&mut e, "toolbar.configure", json!({"items": items}));
        assert_eq!(v["error"]["code"], "invalid_params", "{items}: {v}");
    }
    assert_eq!(e.setting("toolbar"), Some(json!(["refresh", "copy"])));
    let v = run(&mut Engine::new(Context::headless_cli()), "toolbar.configure", json!({"items": []}));
    assert_eq!(v["error"]["code"], "unsupported_context", "{v}");
}
