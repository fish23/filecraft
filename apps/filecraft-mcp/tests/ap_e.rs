//! AP.E, the release gate of the Access Policy (ADDON §7, AT-FC-AP-REG): one restricted session of
//! the real `filecraft-mcp` and `filecraft-cli` binaries does its allowed work and is refused
//! everything else, including a symlink and a hostile archive that lead out. What lies outside
//! stays byte for byte, and no host path reaches the client.
#![cfg(target_os = "linux")]

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};

use common::{Mcp, assert_protocol_only, home};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

const CANARY: &str = "ape-Canary-77c1";

struct Fx {
    t: TempDir,
    root: PathBuf,
}

fn fixture() -> Fx {
    let t = TempDir::new(CANARY);
    let root = t.dir("root");
    t.file("root/in/a.txt", b"alpha");
    t.file("root/in/sub/b.txt", b"beta");
    t.file("root/other/private.txt", b"not granted");
    t.file("outside/sentinel.txt", b"sentinel");
    std::os::unix::fs::symlink(t.path().join("outside"), root.join("in/link-out")).unwrap();
    // Written with the `zip` crate: FileCraft's own writer refuses such a name.
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in [("fine.txt", "ok"), ("../../outside/sentinel.txt", "overwritten")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    t.file("root/in/hostile.zip", &zip.finish().unwrap().into_inner());
    Fx { t, root }
}

fn access(root: &Path) -> Vec<String> {
    ["--root", root.to_str().unwrap(), "--read-root", "./in", "--write-root", "./out"].map(String::from).to_vec()
}

fn at(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

/// Runs a command and, if it became a queued operation, waits for it to complete.
fn done(mcp: &mut Mcp, command: &str, params: Value) {
    let data = mcp.ok(command, params);
    let Some(id) = data["operation_id"].as_u64() else { return };
    for _ in 0..2000 {
        let st = mcp.ok("operation.status", json!({"id": id}));
        match st["state"].as_str().unwrap() {
            "completed" => return,
            "queued" | "running" | "planning" => std::thread::sleep(std::time::Duration::from_millis(5)),
            other => panic!("{command}: {other}: {st}"),
        }
    }
    panic!("{command} does not finish");
}

fn untouched(fx: &Fx) {
    let t = fx.t.path();
    assert_eq!(std::fs::read(t.join("outside/sentinel.txt")).unwrap(), b"sentinel");
    assert_eq!(std::fs::read_dir(t.join("outside")).unwrap().count(), 1);
    assert_eq!(std::fs::read(fx.root.join("in/a.txt")).unwrap(), b"alpha");
    assert_eq!(std::fs::read(fx.root.join("in/sub/b.txt")).unwrap(), b"beta");
    assert_eq!(std::fs::read(fx.root.join("other/private.txt")).unwrap(), b"not granted");
}

#[test]
fn an_mcp_session_does_its_allowed_work_and_nothing_more() {
    let fx = fixture();
    let args = access(&fx.root);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut mcp = Mcp::spawn(&home(&fx.t), fx.t.path(), &args);

    // Allowed: read what is granted for reading, produce inside the write root.
    mcp.ok("nav.goto", json!({"location": at("/in")}));
    assert_eq!(mcp.ok("file.read", json!({"location": at("/in/a.txt")}))["text"], "alpha");
    mcp.ok("file.mkdir", json!({"parent": at("/out"), "name": "made"}));
    mcp.ok("file.write", json!({"location": at("/out/made/n.txt"), "text": "new"}));
    done(&mut mcp, "file.copy", json!({"sources": [at("/in/a.txt"), at("/in/sub")], "dest": at("/out")}));
    done(&mut mcp, "archive.pack", json!({"sources": [at("/in/sub")], "dest": at("/out"), "name": "sub.zip"}));
    done(&mut mcp, "file.delete", json!({"sources": [at("/out/a.txt")], "confirm": true}));
    let out = fx.root.join("out");
    assert_eq!(std::fs::read(out.join("made/n.txt")).unwrap(), b"new");
    assert_eq!(std::fs::read(out.join("sub/b.txt")).unwrap(), b"beta");
    assert!(out.join("sub.zip").is_file() && !out.join("a.txt").exists());

    // A hostile entry never leaves the destination.
    let r = mcp.exec("archive.unpack", json!({"source": at("/in/hostile.zip"), "dest": at("/out"), "subdir": true}));
    untouched(&fx);
    assert!(!fx.root.join("outside").exists(), "{r}");

    // Refused.
    for (command, params) in [
        ("file.move", json!({"sources": [at("/in/a.txt")], "dest": at("/out")})),
        ("file.write", json!({"location": at("/in/new.txt"), "text": "x"})),
        ("file.write", json!({"location": at("/in/a.txt"), "mode": "overwrite", "text": "x"})),
        ("file.delete", json!({"sources": [at("/in/a.txt")], "confirm": true})),
        ("file.mkdir", json!({"parent": at("/"), "name": "beside"})),
        ("file.copy", json!({"sources": [at("/other/private.txt")], "dest": at("/out")})),
        ("file.read", json!({"location": at("/other/private.txt")})),
        ("file.read", json!({"location": at("/in/link-out/sentinel.txt")})),
        ("file.read", json!({"location": at("/in/../other/private.txt")})),
        ("file.write", json!({"location": at("/out/../in/new.txt"), "text": "x"})),
        ("file.copy", json!({"sources": [at("/in/link-out/sentinel.txt")], "dest": at("/out")})),
        ("bookmark.add", json!({"label": "x", "location": at("/in")})),
        ("settings.set", json!({"key": "terminal.always_tui", "value": true})),
        ("file.open", json!({"location": at("/in/a.txt")})),
    ] {
        let env = mcp.exec(command, params.clone());
        assert_eq!(env["status"], "error", "{command} {params}: {env}");
    }
    untouched(&fx);
    assert!(!fx.root.join("in/new.txt").exists() && !fx.root.join("beside").exists());
    assert!(!out.join("private.txt").exists() && !out.join("sentinel.txt").exists());

    let (_, lines, _) = mcp.finish();
    assert_protocol_only(&lines);
    assert!(!lines.iter().any(|l| l.contains(CANARY)), "a host path reached the client");
}

#[test]
fn a_cli_batch_is_refused_with_the_policy_exit_code() {
    let fx = fixture();
    let bin = Path::new(common::BIN).with_file_name("filecraft-cli");
    assert!(bin.exists(), "BLOCKED: {} is built by `cargo test --workspace`", bin.display());
    let h = home(&fx.t);
    let run = |command: Value| {
        let mut args = access(&fx.root);
        args.extend(["run".into(), "--cmd".into(), format!("{}={}", command["command"].as_str().unwrap(), command["params"])]);
        std::process::Command::new(&bin)
            .args(args)
            .env("HOME", &h)
            .env("XDG_STATE_HOME", h.join("state"))
            .env("XDG_CONFIG_HOME", h.join("config"))
            .current_dir(fx.t.path())
            .output()
            .unwrap()
    };
    let ok = run(json!({"command": "file.copy", "params": {"sources": [at("/in/a.txt")], "dest": at("/out")}}));
    assert_eq!(ok.status.code(), Some(0), "{}", String::from_utf8_lossy(&ok.stdout));
    let denied = run(json!({"command": "file.delete", "params": {"sources": [at("/in/a.txt")], "confirm": true}}));
    assert_eq!(denied.status.code(), Some(3), "{}", String::from_utf8_lossy(&denied.stdout));
    assert!(!String::from_utf8_lossy(&denied.stdout).contains(CANARY));
    untouched(&fx);
}
