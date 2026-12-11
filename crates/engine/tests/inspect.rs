//! FC.09 (AT-FC-AP-06C, FC-SB-12, §5a.7): one inspect for CLI `inspect` and MCP `inspect_state`.
//! `session.inspect` carries the session's access policy (redacted for automation: virtual root,
//! no host path) and its sandbox; the owner inspects any visible sandbox by ID.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_model::RawPath;
use filecraft_sandbox::{CreateOptions, DiskReserve, Mode, Shared, Store};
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

fn policy(root: &Path, extra: &[&str], kind: LaunchKind) -> Arc<AccessPolicy> {
    let mut argv: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    argv.extend(extra.iter().map(std::ffi::OsString::from));
    let (args, rest) = AccessArgs::extract(argv).unwrap();
    assert!(rest.is_empty());
    Arc::new(AccessPolicy::resolve(&args, root, kind).unwrap().unwrap())
}

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

#[test]
fn session_inspect_carries_the_access_policy_redacted_for_automation() {
    let t = TempDir::new("inspect-access");
    let root = t.dir("Canary-Inspect-91c2");
    t.dir("Canary-Inspect-91c2/in");
    let mut plain = Engine::new(Context::headless_cli());
    let s = ok(&mut plain, "session.inspect", json!({}));
    assert!(s["panels"].is_array());
    assert_eq!(s["access"], Value::Null, "standard mode");
    assert_eq!(s["sandbox"], Value::Null);

    let mut local = Engine::new(Context::headless_cli().with_access(policy(&root, &["--read-root", "./in"], LaunchKind::Local)));
    let a = ok(&mut local, "session.inspect", json!({}))["access"].clone();
    assert_eq!(a["root"], "/", "on the wire every path is virtual, for a human too (parity with MCP)");
    assert_eq!(a["launch"], "local");
    assert_eq!(a["read"]["paths"][0]["path"], "/in");

    let pol = policy(&root, &["--read-root", "./in", "--write-root", "./out"], LaunchKind::Automation);
    let mut auto = Engine::new(Context::automation(pol).unwrap());
    let out = auto.execute_json(&json!({"schema": 1, "request_id": "i", "command": "session.inspect", "params": {}}).to_string());
    assert!(!out.contains("Canary-Inspect-91c2"), "automation inspect never shows the host root: {out}");
    let a = serde_json::from_str::<Value>(&out).unwrap()["data"]["access"].clone();
    assert_eq!(a["root"], "/", "virtual root");
    assert_eq!(a["launch"], "automation");
    assert_eq!(a["write"]["paths"][0], json!({"path": "/out", "pending": true}), "logical grants, pending shown");
    // Inspect is read-only: the same answer twice, nothing materialised.
    assert_eq!(ok(&mut auto, "session.inspect", json!({}))["access"], a);
    assert!(!root.join("out").exists());
}

#[test]
fn session_inspect_of_a_sandbox_session_and_owner_inspect_by_id() {
    let t = TempDir::new("inspect-sandbox");
    let base = t.dir("base");
    let store_dir = t.path().join("state");
    let store = || Store::open(&store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let sb = store().create(&raw(&base), &CreateOptions { quota: 64 << 20, label: Some("night-01".into()) }).unwrap();
    let id = sb.id().as_hex();
    let mut agent = Engine::new(Context::headless_cli().with_sandbox(Shared::new(sb)));
    let s = ok(&mut agent, "session.inspect", json!({}));
    assert_eq!(s["sandbox"]["id"], id.as_str(), "{s}");
    assert_eq!(s["sandbox"]["label"], "night-01");
    assert_eq!(s["sandbox"]["review_command"], format!("filecraft --review {id}"), "FC-SB-12");
    assert_eq!(s["sandbox"]["diff_command"], format!("filecraft-cli sandbox diff {id}"));
    // The agent's own sandbox by ID too; a foreign ID is refused.
    assert_eq!(ok(&mut agent, "sandbox.inspect", json!({"id": id}))["id"], id.as_str());
    let other = store().create(&raw(&base), &CreateOptions { quota: 64 << 20, label: None }).unwrap();
    let other_id = other.id().as_hex();
    other.close().unwrap();
    assert_eq!(run(&mut agent, "sandbox.inspect", json!({"id": other_id}))["error"]["code"], "policy_denied");
    drop(agent);

    // The owner inspects by ID (read-only, no lock): state, generation, quota, commands.
    let mut owner = Engine::new(Context::headless_cli().with_sandbox_store(store_dir.clone()));
    let i = ok(&mut owner, "sandbox.inspect", json!({"id": other_id}));
    assert_eq!((i["id"].as_str(), i["state"].as_str()), (Some(other_id.as_str()), Some("closed")));
    assert_eq!(i["review_command"], format!("filecraft --review {other_id}"));
    let held = store().open_sandbox(filecraft_model::SandboxId::parse(&other_id).unwrap(), Mode::Write).unwrap();
    assert_eq!(ok(&mut owner, "sandbox.inspect", json!({"id": other_id}))["state"], "active", "inspect needs no lock");
    drop(held);
    assert_eq!(run(&mut owner, "sandbox.inspect", json!({}))["error"]["code"], "invalid_params", "the owner names the sandbox");
    assert_eq!(run(&mut owner, "sandbox.inspect", json!({"id": "nope"}))["error"]["code"], "invalid_params");
    assert_eq!(run(&mut owner, "sandbox.inspect", json!({"id": "0123456789abcdef0123456789abcdef"}))["error"]["code"], "not_found");
}
