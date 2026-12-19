//! `sandbox.create`, `sandbox.open`, `sandbox.close` for the owner (D-52): created for an agent,
//! looked at read-only, never written by the owner's session.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_model::{CommandEnvelope, ErrorCode, FcError, ResponseEnvelope};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Result<Value, FcError> {
    match e.execute(&CommandEnvelope { request_id: "t".into(), command: command.into(), params }) {
        ResponseEnvelope::Ok { data, .. } => Ok(data),
        ResponseEnvelope::Error { error, .. } => Err(error),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_owner_creates_looks_and_never_writes() {
    let t = TempDir::new("sb-owner");
    t.file("base/a.txt", b"alpha");
    let base = json!({"kind": "local", "path": t.path().join("base")});
    let mut e = Engine::new(Context::headless_cli().with_sandbox_store(t.path().join("state")));
    let made = run(&mut e, "sandbox.create", json!({"base": base, "quota": 64 << 20, "label": "night"})).unwrap();
    let id = made["id"].as_str().unwrap().to_owned();
    assert_eq!((made["sandbox"]["state"].as_str(), made["sandbox"]["label"].as_str()), (Some("closed"), Some("night")));
    assert_eq!(run(&mut e, "sandbox.list", json!({})).unwrap()["sandboxes"].as_array().unwrap().len(), 1);
    let root = json!({"kind": "sandbox", "id": id, "rel": "."});
    assert_eq!(run(&mut e, "nav.goto", json!({"location": root})).unwrap_err().code, ErrorCode::PolicyDenied, "not before it is opened");
    let opened = run(&mut e, "sandbox.open", json!({"id": id})).unwrap();
    run(&mut e, "nav.goto", json!({"location": opened["root"]})).unwrap();
    let names = run(&mut e, "nav.list", json!({})).unwrap();
    assert!(names.to_string().contains("a.txt"), "{names}");
    let w = run(&mut e, "file.mkdir", json!({"parent": opened["root"], "name": "x"}));
    assert!(w.is_err(), "the owner's session changes nothing in it");
    let e2 = run(&mut e, "sandbox.open", json!({"id": id, "mode": "write"})).unwrap_err();
    assert!(e2.code == ErrorCode::UnsupportedContext && e2.message.contains("--sandbox-open"));
    run(&mut e, "sandbox.close", json!({"id": id})).unwrap();
    assert_eq!(run(&mut e, "sandbox.close", json!({"id": id})).unwrap_err().code, ErrorCode::NotFound);
    assert!(run(&mut e, "nav.list", json!({})).is_ok(), "what was listed stays until the panel moves");
    for bad in [json!({}), json!({"base": base, "quota": 5}), json!({"base": {"kind": "local", "path": t.path().join("nothing")}})] {
        assert!(run(&mut e, "sandbox.create", bad).is_err());
    }
    assert_eq!(run(&mut e, "sandbox.list", json!({})).unwrap()["sandboxes"].as_array().unwrap().len(), 1, "a refused one leaves nothing");
}
