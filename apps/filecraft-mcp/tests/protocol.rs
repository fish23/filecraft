//! FC.09 step 2 (FC-MCP-01/02, FC-SEC-05, ADDON FC-AP-01): the real `filecraft-mcp` over stdio.
//! Dual-era: MCP 2026-07-28 (stateless, `server/discover`, `_meta` on every request) and the
//! `initialize` handshake of 2025-11-25 / 2025-06-18. Tools `list_commands`, `execute`, `batch`,
//! `inspect_state`; JSON-RPC errors apart from tool errors; stdout carries the protocol only.
#![cfg(target_os = "linux")]

mod common;

use std::time::Duration;

use common::{MODERN, Mcp, assert_protocol_only, command, home};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn vloc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

#[test]
fn start_needs_a_root_or_a_sandbox_and_bad_flags_exit_2() {
    let t = TempDir::new("mcp-gate");
    let h = home(&t);
    let data = t.dir("data");
    let d = data.to_str().unwrap();
    for (args, needle) in [
        (vec![], "--root"),
        (vec!["--read-root", "./x"], "invalid_params"),
        (vec!["--root", d, "--root", d], "invalid_params"),
        (vec!["--root", d, "--write-root", "./missing", "--restrictive-root"], "invalid_params"),
        (vec!["--root", d, "--bogus"], "unknown option"),
        (vec!["--sandbox", d, "--sandbox-open", "0123456789abcdef0123456789abcdef"], "exclude"),
        (vec!["--sandbox-open", "XYZ"], "sandbox ID"),
    ] {
        let out = command(&h, t.path(), &args).stdin(std::process::Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {err}");
        assert!(err.contains(needle), "{args:?}: {err}");
        assert!(out.stdout.is_empty(), "nothing on stdout before the protocol starts: {args:?}");
        assert_eq!(std::fs::read_dir(&h).unwrap().count(), 0, "nothing initialised: {args:?}");
    }
    let out = command(&h, t.path(), &["--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("usage: filecraft-mcp"));
    // A valid root starts the server; end of stdin ends it cleanly.
    let mcp = Mcp::spawn(&h, t.path(), &["--root", d]);
    let (code, lines, _) = mcp.finish();
    assert_eq!(code, Some(0));
    assert!(lines.is_empty(), "no banner on stdout");
}

#[test]
fn modern_discover_list_and_call() {
    let t = TempDir::new("mcp-modern");
    let data = t.dir("data");
    t.file("data/in/b.txt", b"b");
    t.file("data/in/a.txt", b"a");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--read-root", "./in"]);
    let d = mcp.result("server/discover", json!({}));
    assert_eq!(d["resultType"], "complete");
    let versions: Vec<&str> = d["supportedVersions"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(versions[0], MODERN, "the current revision first");
    assert!(versions.contains(&"2025-11-25") && versions.contains(&"2025-06-18"), "{versions:?}");
    assert!(d["capabilities"]["tools"].is_object());
    assert_eq!(d["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "filecraft-mcp");
    assert!(d["instructions"].as_str().is_some_and(|s| s.contains("execute")));

    let tools = mcp.result("tools/list", json!({}));
    assert_eq!(tools["resultType"], "complete");
    assert!(tools["ttlMs"].is_u64() && tools["cacheScope"] == "private", "CacheableResult (2026-07-28): {tools}");
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["batch", "execute", "inspect_state", "list_commands"], "deterministic order");
    for tool in tools["tools"].as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(tool["description"].as_str().is_some_and(|s| !s.is_empty()));
    }

    let list = mcp.call("list_commands", json!({}));
    assert_eq!(list["isError"], false);
    assert_eq!(list["resultType"], "complete");
    let cmds = list["structuredContent"]["commands"].as_array().unwrap();
    let avail = |id: &str| cmds.iter().find(|c| c["id"] == id).unwrap()["available"].clone();
    assert_eq!(avail("nav.goto"), true);
    assert_eq!(avail("file.mkdir"), false, "a root alone grants no writes to MCP (ADDON §3)");
    assert_eq!(avail("file.open"), false);
    assert_eq!(avail("settings.set"), false, "no configuration changes from automation");

    mcp.ok("nav.goto", json!({"location": vloc("/in")}));
    let l = mcp.ok("nav.list", json!({}));
    let names: Vec<&str> = l["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a.txt", "b.txt"]);
    let r = mcp.ok("file.read", json!({"location": vloc("/in/a.txt")}));
    assert_eq!(r["text"], "a", "{r}");
    assert_eq!(mcp.code("file.mkdir", json!({"parent": vloc("/in"), "name": "x"})), "policy_denied");
    assert!(!data.join("in/x").exists());

    let s = mcp.call("inspect_state", json!({}));
    assert_eq!(s["structuredContent"]["access"]["root"], "/");
    assert_eq!(s["structuredContent"]["access"]["launch"], "automation");
    assert!(!s.to_string().contains(data.to_str().unwrap()), "no host path in inspect_state: {s}");
    assert_protocol_only(&mcp.transcript);
}

#[test]
fn unsupported_versions_and_requests_without_a_version() {
    let t = TempDir::new("mcp-version");
    let data = t.dir("data");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap()]);
    let mut meta = common::modern_meta("x", "1");
    meta["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    let v = mcp.request("tools/list", json!({"_meta": meta}));
    assert_eq!(v["error"]["code"], -32022, "UnsupportedProtocolVersionError: {v}");
    assert_eq!(v["error"]["data"]["requested"], "1900-01-01");
    assert!(v["error"]["data"]["supported"].as_array().unwrap().contains(&json!(MODERN)));
    // A legacy version named in `_meta` is not the legacy era: that one starts with initialize.
    let mut meta = common::modern_meta("x", "1");
    meta["io.modelcontextprotocol/protocolVersion"] = json!("2025-06-18");
    assert_eq!(mcp.request("tools/list", json!({"_meta": meta}))["error"]["code"], -32022);
    // Neither `_meta` nor an earlier initialize: an error naming the supported versions.
    mcp.meta = None;
    let v = mcp.request("tools/list", json!({}));
    assert_eq!(v["error"]["code"], -32600, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains(MODERN), "{v}");
    assert_protocol_only(&mcp.transcript);
}

#[test]
fn legacy_initialize_handshake() {
    let t = TempDir::new("mcp-legacy");
    let data = t.dir("data");
    t.file("data/a.txt", b"a");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--read-root", "*"]);
    mcp.meta = None;
    let init = mcp
        .result("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "old-client", "version": "0.9"}}));
    assert_eq!(init["protocolVersion"], "2025-06-18", "a supported legacy version is accepted as asked");
    assert_eq!(init["serverInfo"]["name"], "filecraft-mcp");
    assert!(init["capabilities"]["tools"].is_object());
    assert!(init.get("resultType").is_none(), "legacy results keep the legacy shape: {init}");
    mcp.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert!(mcp.silent_for(Duration::from_millis(300)), "no answer to a notification");
    assert_eq!(mcp.result("ping", json!({})), json!({}));
    let tools = mcp.result("tools/list", json!({}));
    assert_eq!(tools["tools"].as_array().unwrap().len(), 4);
    let r = mcp.call("execute", json!({"command": "nav.goto", "params": {"location": vloc("/")}}));
    assert_eq!(r["isError"], false, "{r}");
    // An unknown legacy version: the server answers with the latest legacy one it has.
    let mut other = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap()]);
    other.meta = None;
    let init = other.result("initialize", json!({"protocolVersion": "2024-01-01", "capabilities": {}, "clientInfo": {"name": "c", "version": "1"}}));
    assert_eq!(init["protocolVersion"], "2025-11-25");
    assert_protocol_only(&mcp.transcript);
}

#[test]
fn jsonrpc_errors_are_apart_from_tool_errors_and_the_server_keeps_going() {
    let t = TempDir::new("mcp-errors");
    let data = t.dir("data");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--read-root", "*"]);
    mcp.send_raw(b"{not json\n");
    let v = mcp.recv();
    assert_eq!((v["error"]["code"].as_i64(), v["id"].is_null()), (Some(-32700), true), "{v}");
    mcp.send(&json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}]));
    assert_eq!(mcp.recv()["error"]["code"], -32600, "no JSON-RPC batches");
    mcp.send(&json!({"jsonrpc": "1.0", "id": 7, "method": "tools/list"}));
    assert_eq!(mcp.recv()["error"]["code"], -32600);
    assert_eq!(mcp.request("no/such/method", json!({}))["error"]["code"], -32601);
    assert_eq!(mcp.request("tools/call", json!({"name": "nope", "arguments": {}}))["error"]["code"], -32602, "unknown tool");
    assert_eq!(mcp.request("tools/call", json!({"name": "execute", "arguments": {}}))["error"]["code"], -32602, "missing command");
    assert_eq!(mcp.request("tools/call", json!({"name": "execute", "arguments": {"command": "nav.list", "bogus": 1}}))["error"]["code"], -32602);
    // An engine error is a tool result with isError, carrying the structured FileCraft error.
    let env = mcp.exec("no.such.command", json!({}));
    assert_eq!(env["error"]["code"], "unknown_command");
    let env = mcp.exec("nav.goto", json!({"location": vloc("/missing")}));
    assert_eq!(env["error"]["code"], "not_found");
    // Limits (FC-SEC-05): an oversized or too deeply nested message is refused, then the next
    // message is served as usual.
    let mut big = vec![b'x'; 9 << 20];
    big.push(b'\n');
    mcp.send_raw(&big);
    let v = mcp.recv();
    assert_eq!((v["error"]["code"].as_i64(), v["id"].is_null()), (Some(-32600), true), "{v}");
    let deep = format!("{{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"ping\",\"params\":{}{}}}\n", "[".repeat(200), "]".repeat(200));
    mcp.send_raw(deep.as_bytes());
    assert_eq!(mcp.recv()["error"]["code"], -32600);
    let r = mcp.call("execute", json!({"command": "nav.goto", "params": {"location": vloc("/")}}));
    assert_eq!(r["isError"], false, "still serving: {r}");
    assert_protocol_only(&mcp.transcript);
}

#[test]
fn batch_is_ordered_with_an_explicit_error_policy() {
    let t = TempDir::new("mcp-batch");
    let data = t.dir("data");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--write-root", "*"]);
    let cmds = json!([
        {"command": "file.mkdir", "params": {"parent": vloc("/"), "name": "one"}},
        {"command": "nav.goto", "params": {"location": vloc("/missing")}, "request_id": "mine"},
        {"command": "file.mkdir", "params": {"parent": vloc("/"), "name": "three"}},
    ]);
    let r = mcp.call("batch", json!({"commands": cmds}));
    assert_eq!(r["isError"], true);
    let s = &r["structuredContent"];
    assert_eq!(s["results"].as_array().unwrap().len(), 2, "stop at the first error by default: {s}");
    assert_eq!(s["results"][1]["request_id"], "mine");
    assert_eq!(s["stopped_at"], 1);
    assert!(data.join("one").is_dir() && !data.join("three").exists(), "no implied rollback");
    let r = mcp.call("batch", json!({"commands": cmds, "on_error": "continue"}));
    assert_eq!(r["structuredContent"]["results"].as_array().unwrap().len(), 3);
    assert!(data.join("three").is_dir());
    assert_eq!(r["structuredContent"]["results"][0]["error"]["code"], "already_exists");
    let many: Vec<Value> = (0..101).map(|_| json!({"command": "nav.list"})).collect();
    assert_eq!(mcp.request("tools/call", json!({"name": "batch", "arguments": {"commands": many}}))["error"]["code"], -32602, "at most 100");
    assert_eq!(mcp.request("tools/call", json!({"name": "batch", "arguments": {"commands": [], "on_error": "maybe"}}))["error"]["code"], -32602);
}

#[test]
fn operations_are_handles_with_status_and_cancel() {
    let t = TempDir::new("mcp-ops");
    let data = t.dir("data");
    t.file("data/src/x.txt", b"new");
    t.file("data/dest/x.txt", b"old");
    t.file("data/src/big.bin", &vec![7u8; 8 << 20]);
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--write-root", "*"]);
    // A copy returns a handle at once; status reaches a terminal state.
    let a = mcp.ok("file.copy", json!({"sources": [vloc("/src/big.bin")], "dest": vloc("/dest")}));
    let op = a["operation_id"].as_u64().unwrap_or_else(|| panic!("an operation handle: {a}"));
    assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    assert_eq!(std::fs::metadata(data.join("dest/big.bin")).unwrap().len(), 8 << 20);
    // A collision the agent asked to decide waits for it; the agent answers through the catalog.
    let a = mcp.ok("file.copy", json!({"sources": [vloc("/src/x.txt")], "dest": vloc("/dest"), "on_collision": "ask"}));
    let op = a["operation_id"].as_u64().unwrap();
    let st = mcp.wait_state(op, &["waiting_decision_planning", "waiting_decision_running"]);
    let req = st["decision"]["id"].as_u64().unwrap_or_else(|| panic!("the pending question: {st}"));
    mcp.ok("operation.resolve_collision", json!({"id": op, "request_id": req, "option": "overwrite"}));
    assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    assert_eq!(std::fs::read(data.join("dest/x.txt")).unwrap(), b"new");
    // Cancel while it waits: nothing changes.
    std::fs::write(data.join("src/x.txt"), b"newer").unwrap();
    let a = mcp.ok("file.copy", json!({"sources": [vloc("/src/x.txt")], "dest": vloc("/dest"), "on_collision": "ask"}));
    let op = a["operation_id"].as_u64().unwrap();
    mcp.wait_state(op, &["waiting_decision_planning", "waiting_decision_running"]);
    mcp.ok("operation.cancel", json!({"id": op}));
    assert_eq!(mcp.wait_terminal(op)["state"], "cancelled");
    assert_eq!(std::fs::read(data.join("dest/x.txt")).unwrap(), b"new");
    // operation.list is bounded to this session's jobs.
    let l = mcp.ok("operation.list", json!({}));
    assert!(l["operations"].as_array().is_some_and(|a| a.len() == 3), "{l}");
    assert_protocol_only(&mcp.transcript);
}

#[test]
fn warnings_go_to_stderr_and_stdout_stays_protocol() {
    let t = TempDir::new("mcp-stderr");
    let data = t.dir("data");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", data.to_str().unwrap(), "--write-root", "./out"]);
    mcp.result("server/discover", json!({}));
    mcp.exec("nav.goto", json!({"location": vloc("/nowhere")}));
    let (code, lines, err) = mcp.finish();
    assert_eq!(code, Some(0));
    assert!(err.contains("warning") && err.contains("./out"), "the pending grant warning on stderr: {err}");
    assert_protocol_only(&lines);
    assert!(!lines.iter().any(|l| l.contains(data.to_str().unwrap())), "no host root on stdout");
}
