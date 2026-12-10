//! Review finding B1 (2026-12-10): `file.read`, `file.find`-style reads and the F3 viewer on a
//! FIFO answer at once with an error instead of blocking the engine (CLI/MCP are synchronous: a
//! blocked read would freeze the whole server). Unrestricted and restricted sessions alike.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_model::{ErrorCode, Location};
use filecraft_testkit::{TempDir, within};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(5);

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn read_code(ctx: Context, path: String) -> String {
    within(LIMIT, "file.read on a FIFO", move || {
        let mut e = Engine::new(ctx);
        let v = run(&mut e, "file.read", json!({"location": {"kind": "local", "path": path}}));
        v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
    })
}

#[test]
fn file_read_on_a_fifo_fails_at_once_unrestricted() {
    let t = TempDir::new("eng-fifo");
    let p = t.fifo("pipe");
    assert_eq!(read_code(Context::headless_cli(), p.to_str().unwrap().to_owned()), "invalid_params");
}

#[test]
fn file_read_on_a_fifo_fails_at_once_in_a_restricted_session() {
    let t = TempDir::new("eng-fifo-root");
    let root = t.dir("r");
    t.fifo("r/pipe");
    let args = vec!["--root".into(), root.clone().into_os_string()];
    let (args, _) = AccessArgs::extract(args).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Local).unwrap().unwrap();
    let ctx = Context::headless_cli().with_access(Arc::new(policy));
    assert_eq!(read_code(ctx, "/pipe".to_owned()), "invalid_params");
}

#[test]
fn the_viewer_task_on_a_fifo_fails_at_once() {
    let t = TempDir::new("eng-fifo-view");
    let p = t.fifo("pipe");
    let e = Engine::new(Context::headless_cli());
    let task = e.read_task(Location::Local(filecraft_platform::path_to_raw(&p)), 1024);
    let code = within(LIMIT, "F3 on a FIFO", move || task().map(drop).unwrap_err().code);
    assert_eq!(code, ErrorCode::InvalidParams);
}
