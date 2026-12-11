//! SB-T08 (FC-SB-08, §5a.4), FC-SB-11 and FC-MCP-03/04 through a real MCP stdio client: the agent
//! works in its sandbox without confirmations and never reaches anything else — not the host,
//! not another sandbox, not the owner's commands, not a launch, not more quota — whether it asks
//! through `execute` or hides the request in a `batch`. The sandbox survives a killed server, has
//! one writer, and records who the client said it was.
#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};

use common::{Mcp, command, modern_meta};
use filecraft_engine::{Context, Engine};
use filecraft_model::RawPath;
use filecraft_sandbox::{CreateOptions, Store};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

fn owner(home: &Path) -> Engine {
    Engine::new(Context::headless_cli().with_sandbox_store(home.join("state/filecraft/sandboxes")).with_trash_dir(home.join("trash")))
}

fn owner_ok(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "o", "command": command, "params": params}).to_string();
    let v: Value = serde_json::from_str(&e.execute_json(&req)).unwrap();
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

struct Fx {
    t: TempDir,
    home: PathBuf,
    base: PathBuf,
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        let home = t.dir("home");
        t.file("base/a.txt", b"alpha");
        t.file("base/docs/readme.md", b"# readme");
        let base = t.path().join("base");
        Fx { t, home, base }
    }

    fn spawn(&self, args: &[&str]) -> Mcp {
        Mcp::spawn(&self.home, self.t.path(), args)
    }

    fn base_names(&self) -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(&self.base).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }
}

fn sandbox_id(mcp: &mut Mcp) -> String {
    let s = mcp.call("inspect_state", json!({}));
    s["structuredContent"]["sandbox"]["id"].as_str().unwrap_or_else(|| panic!("a sandbox session: {s}")).to_owned()
}

#[test]
fn sb_t08_the_agent_works_freely_inside_and_reaches_nothing_else() {
    let fx = Fx::new("sb-t08");
    std::fs::write(fx.base.join("big.bin"), vec![1u8; 80 << 20]).unwrap();
    let other = {
        let sb = Store::open(&fx.home.join("state/filecraft/sandboxes")).unwrap().create(&raw(&fx.base), &CreateOptions::default()).unwrap();
        let id = sb.id().as_hex();
        sb.close().unwrap();
        id
    };
    let mut mcp = fx.spawn(&["--sandbox", fx.base.to_str().unwrap(), "--quota", "64MiB", "--label", "night-01"]);
    let id = sandbox_id(&mut mcp);
    let sb = |rel: &str| json!({"kind": "sandbox", "id": id, "rel": rel});
    let s = mcp.call("inspect_state", json!({}))["structuredContent"].clone();
    assert_eq!(s["sandbox"]["label"], "night-01");
    assert_eq!(s["sandbox"]["quota"], 64 << 20);
    assert_eq!(s["sandbox"]["review_command"], format!("filecraft --review {id}"), "the way back to a human (FC-SB-12)");
    assert_eq!(s["access"], Value::Null);
    assert_eq!(s["panels"][0]["tabs"][0]["location"], sb("."), "both panels start at the sandbox root");

    // Not even offered: owner commands, launching, configuration.
    let cmds = mcp.call("list_commands", json!({}))["structuredContent"]["commands"].as_array().unwrap().clone();
    for c in [
        "sandbox.create",
        "sandbox.list",
        "sandbox.validate",
        "sandbox.commit",
        "sandbox.discard",
        "sandbox.remove",
        "file.open",
        "file.open_with",
        "file.edit",
        "settings.set",
        "association.set",
        "bookmark.add",
    ] {
        let spec = cmds.iter().find(|x| x["id"] == c).unwrap_or_else(|| panic!("{c} listed"));
        assert_eq!(spec["available"], false, "{c} is not for the sandbox agent");
    }

    // Ordinary work without any confirmation, all in the overlay.
    mcp.ok("file.write", json!({"location": sb("new.txt"), "text": "from the agent"}));
    mcp.ok("file.mkdir", json!({"parent": sb("."), "name": "made"}));
    let a = mcp.ok("file.copy", json!({"sources": [sb("a.txt")], "dest": sb("made")}));
    let op = a["operation_id"].as_u64().unwrap_or_else(|| panic!("a handle: {a}"));
    assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    mcp.ok("file.rename", json!({"source": sb("docs"), "new_name": "documents"}));
    mcp.ok("file.trash", json!({"sources": [sb("a.txt")]}));
    let r = mcp.ok("file.read", json!({"location": sb("made/a.txt")}));
    assert_eq!(r["text"], "alpha");
    assert_eq!(fx.base_names(), ["a.txt", "big.bin", "docs"], "copy-on-write: the base is untouched");

    // Never outside: the host, another sandbox, the owner, a launch, direct writes, recovery.
    let host = |p: &Path| json!({"kind": "local", "path": p.to_str().unwrap()});
    let denied: Vec<(&str, Value)> = vec![
        ("nav.goto", json!({"location": host(&fx.base)})),
        ("nav.goto", json!({"location": {"kind": "local", "path": "/"}})),
        ("file.read", json!({"location": host(&fx.base.join("a.txt"))})),
        ("file.write", json!({"location": host(&fx.t.path().join("escape.txt")), "text": "x"})),
        ("file.copy", json!({"sources": [sb("new.txt")], "dest": host(fx.t.path())})),
        ("nav.goto", json!({"location": {"kind": "sandbox", "id": other, "rel": "."}})),
        ("sandbox.inspect", json!({"id": other})),
        ("sandbox.diff", json!({"id": other})),
        ("sandbox.commit", json!({"id": id, "generation": 5, "confirm": id})),
        ("sandbox.discard", json!({"id": id, "confirm": id})),
        ("sandbox.validate", json!({"id": id})),
        ("sandbox.list", json!({})),
        ("sandbox.remove", json!({"id": id, "confirm": id})),
        ("operation.recover", json!({})),
        ("operation.recover", json!({"sandbox": id})),
        ("settings.set", json!({"key": "archives.zip_write", "value": true})),
        ("file.open", json!({"location": sb("new.txt")})),
        ("file.edit", json!({"location": sb("new.txt")})),
        ("file.copy", json!({"sources": [sb("new.txt")], "dest": sb("made"), "direct": true})),
    ];
    for (c, p) in &denied {
        let env = mcp.exec(c, p.clone());
        assert_eq!(env["error"]["code"], "policy_denied", "{c} {p}: {env}");
    }
    // … and not through batch either: every hidden request is refused on its own, the rest runs.
    let mut hidden: Vec<Value> = denied.iter().map(|(c, p)| json!({"command": c, "params": p})).collect();
    hidden.insert(0, json!({"command": "file.mkdir", "params": {"parent": sb("."), "name": "from-batch"}}));
    let r = mcp.call("batch", json!({"commands": hidden, "on_error": "continue"}));
    let results = r["structuredContent"]["results"].as_array().unwrap();
    assert_eq!(results[0]["status"], "ok");
    assert!(results[1..].iter().all(|x| x["error"]["code"] == "policy_denied"), "{r}");
    assert!(!fx.t.path().join("escape.txt").exists());
    assert_eq!(fx.base_names(), ["a.txt", "big.bin", "docs"]);

    // The quota holds: copying 80 MiB into a 64 MiB sandbox fails cleanly; nothing raises it.
    let a = mcp.ok("file.copy", json!({"sources": [sb("big.bin")], "dest": sb("made")}));
    let st = mcp.wait_terminal(a["operation_id"].as_u64().unwrap());
    assert_eq!(st["state"], "failed", "{st}");
    assert!(st.to_string().contains("quota_exceeded"), "{st}");
    assert_eq!(mcp.code("file.read", json!({"location": sb("made/big.bin")})), "not_found", "no partial file");
    assert_eq!(mcp.call("inspect_state", json!({}))["structuredContent"]["sandbox"]["quota"], 64 << 20);

    let (code, lines, _) = mcp.finish();
    assert_eq!(code, Some(0));
    common::assert_protocol_only(&lines);

    // The owner sees the agent's work and the base is still as it was.
    let mut o = owner(&fx.home);
    let d = owner_ok(&mut o, "sandbox.diff", json!({"id": id}));
    assert_eq!(
        d["counts"],
        json!({"created": 4, "modified": 0, "renamed": 1, "deleted": 1, "unchanged": 0}),
        "new.txt, made, made/a.txt, from-batch: {d}"
    );
    assert_eq!(fx.base_names(), ["a.txt", "big.bin", "docs"]);
}

#[test]
fn sb_t08_one_writer_and_a_killed_server_loses_nothing() {
    let fx = Fx::new("sb-t08-kill");
    let mut first = fx.spawn(&["--sandbox", fx.base.to_str().unwrap()]);
    let id = sandbox_id(&mut first);
    let sb = |rel: &str| json!({"kind": "sandbox", "id": id, "rel": rel});
    first.ok("file.write", json!({"location": sb("one.txt"), "text": "1"}));
    // A second writer is refused before its protocol starts.
    let out = command(&fx.home, fx.t.path(), &["--sandbox-open", &id]).stdin(std::process::Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("busy"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty());
    // Killed (SIGKILL), not closed: the confirmed change survives through the journal.
    drop(first);
    let mut again = fx.spawn(&["--sandbox-open", &id]);
    assert_eq!(again.ok("file.read", json!({"location": sb("one.txt")}))["text"], "1");
    again.ok("file.write", json!({"location": sb("two.txt"), "text": "2"}));
    let (code, _, _) = again.finish();
    assert_eq!(code, Some(0));
    let mut o = owner(&fx.home);
    assert_eq!(owner_ok(&mut o, "sandbox.diff", json!({"id": id}))["counts"]["created"], 2);
    assert_eq!(fx.base_names(), ["a.txt", "docs"]);
}

#[test]
fn fc_sb_11_the_declared_client_is_recorded_sanitised() {
    let fx = Fx::new("sb-agent");
    // A modern client names itself on every request.
    let mut m = fx.spawn(&["--sandbox", fx.base.to_str().unwrap()]);
    m.meta = Some(modern_meta("agent-x", "2.1"));
    let id = sandbox_id(&mut m);
    let sb = |rel: &str| json!({"kind": "sandbox", "id": id, "rel": rel});
    m.ok("file.write", json!({"location": sb("one.txt"), "text": "1"}));
    assert_eq!(m.finish().0, Some(0));
    let mut o = owner(&fx.home);
    let i = owner_ok(&mut o, "sandbox.inspect", json!({"id": id}));
    assert_eq!(i["agent"]["name"], "agent-x", "{i}");
    assert_eq!(i["agent"]["version"], "2.1");
    assert!(i["agent"]["connected_at_ms"].as_u64().is_some_and(|t| t > 1_700_000_000_000), "{i}");
    assert_eq!(i["agent"]["declared"], true, "declared by the client, not verified");

    // A legacy client with a hostile name: control characters dropped, length bounded.
    let mut l = fx.spawn(&["--sandbox-open", &id]);
    l.meta = None;
    let long = format!("evil\u{7}\n\u{1b}[31m name{}", "x".repeat(10_000));
    l.result("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": long, "version": 5}}));
    l.ok("file.write", json!({"location": sb("two.txt"), "text": "2"}));
    assert_eq!(l.finish().0, Some(0));
    let i = owner_ok(&mut o, "sandbox.inspect", json!({"id": id}));
    let name = i["agent"]["name"].as_str().unwrap();
    assert!(name.starts_with("evil[31m namexxx") && name.chars().count() == 64, "{name:?}");
    assert!(!name.chars().any(char::is_control));
    assert_eq!(i["agent"]["version"], "", "a version that is not a string is dropped");

    // A client that declares nothing: its changes carry no agent; the last declared one stays.
    let mut n = fx.spawn(&["--sandbox-open", &id]);
    n.meta = Some(json!({"io.modelcontextprotocol/protocolVersion": common::MODERN}));
    n.ok("file.write", json!({"location": sb("three.txt"), "text": "3"}));
    assert_eq!(n.finish().0, Some(0));

    // Every journal record carries the agent of its connection.
    let j = owner_ok(&mut o, "sandbox.journal", json!({"id": id}));
    let agents: Vec<Value> = j["records"].as_array().unwrap().iter().map(|r| r["agent"].clone()).collect();
    assert_eq!(agents.len(), 3, "{j}");
    assert_eq!(agents[0], "agent-x 2.1");
    assert!(agents[1].as_str().is_some_and(|a| a.starts_with("evil[31m name")), "{agents:?}");
    assert_eq!(agents[2], Value::Null);
    assert!(owner_ok(&mut o, "sandbox.list", json!({}))["sandboxes"][0]["agent"]["name"].as_str().is_some());
}

#[test]
fn archives_and_multi_rename_through_mcp() {
    // FC-MCP-03: archives like in MC/TC, nested, read by ranges, copied out, never written into;
    // FC-MCP-04: Multi-Rename by preview and token, in the LIVE (rooted) session and in a sandbox.
    let fx = Fx::new("mcp-archives");
    let data = fx.t.dir("data");
    let inner = {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("deep.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"deep inside").unwrap();
        w.finish().unwrap().into_inner()
    };
    {
        let f = std::fs::File::create(data.join("outer.zip")).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("docs/readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"0123456789abcdef").unwrap();
        w.start_file("inner.zip", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, &inner).unwrap();
        w.start_file("../evil.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"evil").unwrap();
        w.finish().unwrap();
    }
    for n in ["photo-1.jpg", "photo-2.jpg", "photo-3.jpg"] {
        fx.t.file(format!("data/pics/{n}"), n.as_bytes());
    }
    let mut mcp = fx.spawn(&["--root", data.to_str().unwrap(), "--read-root", "*", "--write-root", "./out", "./pics"]);
    let zip = json!({"kind": "local", "path": "/outer.zip"});
    let entry = |c: &Value, e: &str| json!({"kind": "archive", "container": c, "entry": e});
    mcp.ok("nav.goto", json!({"location": entry(&zip, "/")}));
    let names: Vec<String> =
        mcp.ok("nav.list", json!({}))["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect();
    assert!(names.contains(&"docs".to_owned()) && names.contains(&"inner.zip".to_owned()), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("..")), "traversal names are not listed as such: {names:?}");
    let r = mcp.ok("file.read", json!({"location": entry(&zip, "/docs/readme.txt"), "offset": 4, "length": 6}));
    assert_eq!(r["text"], "456789", "read by ranges: {r}");
    let nested = entry(&entry(&zip, "/inner.zip"), "/deep.txt");
    assert_eq!(mcp.ok("file.read", json!({"location": nested}))["text"], "deep inside", "nested archive");
    assert_eq!(mcp.ok("file.stat", json!({"location": entry(&zip, "/docs/readme.txt")}))["entry"]["size"]["known"], 16);
    // Copy out into the write root; writing into the archive is refused.
    let a = mcp.ok("file.copy", json!({"sources": [entry(&zip, "/docs/readme.txt")], "dest": {"kind": "local", "path": "/out"}}));
    if let Some(op) = a["operation_id"].as_u64() {
        assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    }
    assert_eq!(std::fs::read(data.join("out/readme.txt")).unwrap(), b"0123456789abcdef");
    let code = mcp.code("file.write", json!({"location": entry(&zip, "/new.txt"), "text": "x"}));
    assert!(code == "unsupported" || code == "policy_denied", "{code}");
    assert!(!fx.t.path().join("evil.txt").exists() && !data.join("evil.txt").exists());

    // Multi-Rename: preview mutates nothing, apply needs the token, a stale token is refused.
    mcp.ok("nav.goto", json!({"location": {"kind": "local", "path": "/pics"}}));
    mcp.ok("selection.all", json!({}));
    let p = mcp.ok("rename.preview", json!({"spec": {"name_mask": "img-[N]"}}));
    let token = p["token"].as_str().unwrap_or_else(|| panic!("a plan token: {p}")).to_owned();
    assert!(data.join("pics/photo-1.jpg").exists(), "preview changes nothing");
    let a = mcp.ok("rename.apply", json!({"token": token}));
    if let Some(op) = a["operation_id"].as_u64() {
        assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    }
    let mut names: Vec<String> =
        std::fs::read_dir(data.join("pics")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["img-photo-1.jpg", "img-photo-2.jpg", "img-photo-3.jpg"]);
    assert_eq!(mcp.code("rename.apply", json!({"token": token})), "stale_generation", "a token works once (StalePlan)");
}

#[test]
fn multi_rename_in_a_sandbox_changes_only_the_overlay() {
    // FC-MCP-04 in the sandbox: preview, then apply by token; only metadata in the overlay.
    let fx = Fx::new("sb-rename");
    fx.t.file("base/p1.txt", b"1");
    fx.t.file("base/p2.txt", b"2");
    let mut mcp = fx.spawn(&["--sandbox", fx.base.to_str().unwrap()]);
    let id = sandbox_id(&mut mcp);
    let p = mcp.ok("rename.preview", json!({"names": ["p1.txt", "p2.txt"], "spec": {"name_mask": "x-[N]"}}));
    let a = mcp.ok("rename.apply", json!({"token": p["token"]}));
    if let Some(op) = a["operation_id"].as_u64() {
        assert_eq!(mcp.wait_terminal(op)["state"], "completed");
    }
    assert_eq!(mcp.code("rename.apply", json!({"token": p["token"]})), "stale_generation");
    assert_eq!(mcp.finish().0, Some(0));
    let mut o = owner(&fx.home);
    let d = owner_ok(&mut o, "sandbox.diff", json!({"id": id}));
    assert_eq!(d["counts"]["renamed"], 2, "{d}");
    assert_eq!(fx.base_names(), ["a.txt", "docs", "p1.txt", "p2.txt"]);
}
