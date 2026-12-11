//! AT-FC-AP-06C (ADDON Access Policy): CLI `inspect` and MCP `inspect_state` show the same
//! structured policy for the same configuration, both without host paths; listings are paged;
//! a refused request says nothing about what lies outside the grants (no existence oracle), and
//! MCP stdout stays protocol through warnings and errors.
#![cfg(target_os = "linux")]

mod common;

use std::path::Path;

use common::{Mcp, assert_protocol_only, home};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn cli(home: &Path, cwd: &Path, args: &[&str]) -> (Option<i32>, Vec<Value>, String) {
    let bin = Path::new(common::BIN).with_file_name("filecraft-cli");
    assert!(bin.exists(), "BLOCKED: {} is built by `cargo test --workspace`", bin.display());
    let out = std::process::Command::new(bin)
        .args(args)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .current_dir(cwd)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines = stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (out.status.code(), lines, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn cli_inspect_and_mcp_inspect_state_agree_without_host_paths() {
    let t = TempDir::new("ap06c-Canary-5e1d");
    let h = home(&t);
    let root = t.dir("root");
    t.dir("root/in");
    let r = root.to_str().unwrap();
    let access = ["--root", r, "--read-root", "./in", "--write-root", "./out"];
    let mut cli_args = access.to_vec();
    cli_args.push("inspect");
    let (code, lines, err) = cli(&h, t.path(), &cli_args);
    assert_eq!(code, Some(0), "{err}");
    let from_cli = lines[0]["data"].clone();
    let mut mcp = Mcp::spawn(&h, t.path(), &access);
    let from_mcp = mcp.call("inspect_state", json!({}))["structuredContent"].clone();
    // The same structure; only the launch kind differs (a human's CLI vs automation).
    let strip = |v: &Value| {
        let mut v = v.clone();
        v["access"]["launch"] = Value::Null;
        v
    };
    assert_eq!(strip(&from_cli), strip(&from_mcp), "parity\n cli: {from_cli}\n mcp: {from_mcp}");
    assert_eq!((from_cli["access"]["launch"].as_str(), from_mcp["access"]["launch"].as_str()), (Some("local"), Some("automation")));
    for v in [&from_cli, &from_mcp] {
        assert!(!v.to_string().contains("Canary-5e1d"), "no host path: {v}");
        assert_eq!(v["access"]["root"], "/");
    }
    let (_, lines, err) = mcp.finish();
    assert_protocol_only(&lines);
    assert!(err.contains("warning"), "the pending grant warning went to stderr: {err}");
}

#[test]
fn listings_are_paged_and_refusals_reveal_nothing_outside() {
    let t = TempDir::new("ap06c-paging");
    let root = t.dir("root");
    for i in 0..25 {
        t.file(format!("root/in/f{i:02}.txt"), b"x");
    }
    t.file("root/secret/exists.txt", b"s");
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", root.to_str().unwrap(), "--read-root", "./in"]);
    mcp.ok("nav.goto", json!({"location": {"kind": "local", "path": "/in"}}));
    let page = mcp.ok("nav.list", json!({"offset": 20, "limit": 10}));
    assert_eq!((page["total"].as_u64(), page["offset"].as_u64()), (Some(25), Some(20)));
    assert_eq!(page["entries"].as_array().unwrap().len(), 5);
    assert_eq!(mcp.code("nav.list", json!({"limit": 1_000_000})), "invalid_params", "pages are bounded");
    // Outside the grants: an existing and a missing path are refused alike.
    let a = mcp.exec("file.stat", json!({"location": {"kind": "local", "path": "/secret/exists.txt"}}));
    let b = mcp.exec("file.stat", json!({"location": {"kind": "local", "path": "/secret/missing.txt"}}));
    assert_eq!(a["error"]["code"], "policy_denied", "{a}");
    let msg = |v: &Value| v["error"]["message"].as_str().unwrap().replace("exists", "X").replace("missing", "X");
    assert_eq!((a["error"]["code"].clone(), msg(&a)), (b["error"]["code"].clone(), msg(&b)), "no existence oracle:\n{a}\n{b}");
    let c = mcp.exec("nav.goto", json!({"location": {"kind": "local", "path": "/secret"}}));
    let d = mcp.exec("nav.goto", json!({"location": {"kind": "local", "path": "/nothing-here"}}));
    assert_eq!(c["error"]["code"], d["error"]["code"], "{c}\n{d}");
    // The root's listing shows only the granted branch.
    mcp.ok("nav.goto", json!({"location": {"kind": "local", "path": "/"}}));
    let names: Vec<String> =
        mcp.ok("nav.list", json!({}))["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(names, ["in"]);
    let (_, lines, _) = mcp.finish();
    assert_protocol_only(&lines);
}
