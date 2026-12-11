//! SB-T01 (FC-SB-01): SandboxFS is one VFS provider for every frontend. The same work — a new
//! directory, a rename, a removal — done by keys in the shared interactive layer (the
//! `filecraft-frontend` state that GUI and TUI only draw; their key parity is the FC.06b/REV4
//! parity gate), by `filecraft-cli --sandbox-open` and by `filecraft-mcp --sandbox-open` ends in
//! the same merged view and the same diff, and never touches the base.
#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};

use common::{Mcp, command};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, Key, Mods};
use filecraft_model::RawPath;
use filecraft_sandbox::{CreateOptions, Shared, Store};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{Step, run_headless, settle};
use serde_json::{Value, json};

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

fn base(t: &TempDir, name: &str) -> PathBuf {
    for (f, body) in [("alpha.txt", "alpha"), ("beta.log", "0123456789"), ("gamma.md", "# gamma")] {
        t.file(format!("{name}/{f}"), body.as_bytes());
    }
    t.path().join(name)
}

fn store(home: &Path) -> Store {
    Store::open(&home.join("state/filecraft/sandboxes")).unwrap()
}

fn new_sandbox(home: &Path, base: &Path) -> String {
    let sb = store(home).create(&raw(base), &CreateOptions { quota: 64 << 20, label: None }).unwrap();
    let id = sb.id().as_hex();
    sb.close().unwrap();
    id
}

/// One diff item: kind, from, to, entry kind.
type Item = (String, Value, Value, String);

/// What the owner sees: the diff items, and the merged root listing.
fn result(home: &Path, id: &str) -> (Vec<Item>, Vec<String>) {
    let mut owner = Engine::new(Context::headless_cli().with_sandbox_store(home.join("state/filecraft/sandboxes")));
    let req = json!({"schema": 1, "request_id": "d", "command": "sandbox.diff", "params": {"id": id}}).to_string();
    let d: Value = serde_json::from_str(&owner.execute_json(&req)).unwrap();
    assert_eq!(d["status"], "ok", "{d}");
    let mut items: Vec<Item> = d["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap().to_owned(), i["from_rel"].clone(), i["to_rel"].clone(), i["entry_kind"].as_str().unwrap().to_owned()))
        .collect();
    items.sort_by_key(|i| format!("{i:?}"));
    // The merged view, through a reader of the sandbox.
    let sb = store(home).open_sandbox(filecraft_model::SandboxId::parse(id).unwrap(), filecraft_sandbox::Mode::Read).unwrap();
    let mut names: Vec<String> =
        sb.list(&filecraft_sandbox::VPath::root()).unwrap().into_iter().map(|e| String::from_utf8_lossy(e.name.as_bytes()).into_owned()).collect();
    names.sort();
    (items, names)
}

fn untouched(base: &Path) {
    let mut names: Vec<String> = std::fs::read_dir(base).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["alpha.txt", "beta.log", "gamma.md"], "the base never changes");
}

#[test]
fn sb_t01_keys_cli_and_mcp_reach_the_same_sandbox_result() {
    let t = TempDir::new("sb-t01");
    let home = t.dir("home");

    // 1. Keys in the shared interactive layer (what GUI and TUI do on F7, Shift+F6, F8).
    let b1 = base(&t, "base-keys");
    let id1 = new_sandbox(&home, &b1);
    {
        let sb = store(&home).open_sandbox(filecraft_model::SandboxId::parse(&id1).unwrap(), filecraft_sandbox::Mode::Write).unwrap();
        let mut fe = Frontend::new(Engine::new(Context::desktop().with_sandbox(Shared::new(sb))));
        let root = fe.engine().sandbox_root().unwrap();
        fe.open_locations(&root, &root);
        let k = |k: Key| Step::Key(Mods::NONE, k);
        run_headless(
            &mut fe,
            &[
                k(Key::F(7)),
                Step::Field("made"),
                k(Key::Enter),
                Step::Text("be"),
                k(Key::Escape),
                Step::Key(Mods::SHIFT, Key::F(6)),
                Step::Field("2"),
                k(Key::Enter),
                Step::Text("ga"),
                k(Key::Escape),
                k(Key::F(8)),
                k(Key::Enter),
            ],
        );
        settle(&mut fe);
        assert!(fe.status.as_deref().is_none_or(|s| !s.contains("error")), "status: {:?}", fe.status);
    }

    // 2. The CLI as the sandbox's agent.
    let b2 = base(&t, "base-cli");
    let id2 = new_sandbox(&home, &b2);
    let cli = Path::new(common::BIN).with_file_name("filecraft-cli");
    assert!(cli.exists(), "BLOCKED: {} is built by `cargo test --workspace`", cli.display());
    let sb2 = |rel: &str| json!({"kind": "sandbox", "id": id2, "rel": rel});
    let cmds = [
        format!("file.mkdir={}", json!({"parent": sb2("."), "name": "made"})),
        format!("file.rename={}", json!({"source": sb2("beta.log"), "new_name": "beta.log2"})),
        format!("file.trash={}", json!({"sources": [sb2("gamma.md")]})),
    ];
    let mut args = vec!["--sandbox-open", id2.as_str(), "run"];
    for c in &cmds {
        args.extend(["--cmd", c.as_str()]);
    }
    let out = std::process::Command::new(&cli)
        .args(&args)
        .env("HOME", &home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));

    // 3. MCP as the sandbox's agent, through a real stdio client.
    let b3 = base(&t, "base-mcp");
    let id3 = new_sandbox(&home, &b3);
    let sb3 = |rel: &str| json!({"kind": "sandbox", "id": id3, "rel": rel});
    let mut mcp = Mcp::spawn(&home, t.path(), &["--sandbox-open", &id3]);
    let r = mcp.call(
        "batch",
        json!({"commands": [
            {"command": "file.mkdir", "params": {"parent": sb3("."), "name": "made"}},
            {"command": "file.rename", "params": {"source": sb3("beta.log"), "new_name": "beta.log2"}},
            {"command": "file.trash", "params": {"sources": [sb3("gamma.md")]}},
        ]}),
    );
    assert_eq!(r["isError"], false, "{r}");
    let (code, _, err) = mcp.finish();
    assert_eq!(code, Some(0), "{err}");
    let _ = command; // the hermetic environment helper is shared with the other MCP tests

    let expected = vec![
        ("created".to_owned(), Value::Null, json!("made"), "dir".to_owned()),
        ("deleted".to_owned(), json!("gamma.md"), Value::Null, "file".to_owned()),
        ("renamed".to_owned(), json!("beta.log"), json!("beta.log2"), "file".to_owned()),
    ];
    let names = vec!["alpha.txt".to_owned(), "beta.log2".to_owned(), "made".to_owned()];
    for (how, id, b) in [("keys", &id1, &b1), ("cli", &id2, &b2), ("mcp", &id3, &b3)] {
        let (items, merged) = result(&home, id);
        assert_eq!(items, expected, "{how}: the diff");
        assert_eq!(merged, names, "{how}: the merged view");
        untouched(b);
    }
}
