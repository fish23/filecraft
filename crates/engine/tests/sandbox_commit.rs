//! FC.08 step 4 in the engine (FC-SB-06/07, §5a.4, §5a.7, AT-FC-AP-05B): `sandbox.list`,
//! `sandbox.diff`, `sandbox.journal`, `sandbox.validate`, `sandbox.commit`, `sandbox.discard` and
//! the recovery of a commit. Commit and discard are owner actions with an explicit confirmation
//! (the sandbox ID), never available inside a sandbox session; a restricted owner commits only
//! within its write scope, and deletions go to the trash (D-18).
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_model::{RawPath, SandboxId};
use filecraft_sandbox::{CreateOptions, DiskReserve, Mode, Shared, Store, VPath, WriteOptions};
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

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

fn vp(s: &str) -> VPath {
    VPath::parse(s.as_bytes()).unwrap()
}

struct Fx {
    t: TempDir,
    store_dir: PathBuf,
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        t.file("base/a.txt", b"alpha");
        t.file("base/old.txt", b"old");
        t.file("base/docs/readme.md", b"# readme");
        let store_dir = t.path().join("state");
        Fx { t, store_dir }
    }

    fn base(&self) -> PathBuf {
        self.t.path().join("base")
    }

    fn store(&self) -> Store {
        Store::open(&self.store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 })
    }

    /// The agent's work, done through the store as the sandbox's writer.
    fn agent(&self, base: &Path, work: impl FnOnce(&mut filecraft_sandbox::Sandbox)) -> SandboxId {
        let mut sb = self.store().create(&raw(base), &CreateOptions { quota: 256 << 20, label: Some("night-01".into()) }).unwrap();
        work(&mut sb);
        let id = sb.id();
        sb.close().unwrap();
        id
    }

    fn owner(&self) -> Engine {
        Engine::new(Context::headless_cli().with_sandbox_store(self.store_dir.clone()).with_trash_dir(self.t.path().join("trash")))
    }
}

fn write(sb: &mut filecraft_sandbox::Sandbox, p: &str, data: &[u8]) {
    sb.write_file(&vp(p), &mut &data[..], &WriteOptions::default()).unwrap();
}

fn typical(sb: &mut filecraft_sandbox::Sandbox) {
    write(sb, "new.txt", b"new");
    sb.remove(&vp("old.txt")).unwrap();
    sb.rename(&vp("docs"), &vp("documents")).unwrap();
}

#[test]
fn the_owner_reviews_validates_and_commits() {
    let fx = Fx::new("sbo-commit");
    let id = fx.agent(&fx.base(), typical);
    let hex = id.as_hex();
    let mut e = fx.owner();
    let list = ok(&mut e, "sandbox.list", json!({}));
    let me = list["sandboxes"].as_array().unwrap().iter().find(|s| s["id"] == hex.as_str()).unwrap().clone();
    assert_eq!((me["state"].as_str(), me["generation"].as_u64(), me["label"].as_str()), (Some("closed"), Some(3), Some("night-01")));
    let diff = ok(&mut e, "sandbox.diff", json!({"id": hex}));
    assert_eq!(diff["counts"], json!({"created": 1, "modified": 0, "renamed": 1, "deleted": 1, "unchanged": 0}));
    assert_eq!(diff["total"], 3);
    let kinds: Vec<(String, Value, Value)> = diff["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap().to_owned(), i["from_rel"].clone(), i["to_rel"].clone()))
        .collect();
    assert!(kinds.contains(&("renamed".into(), json!("docs"), json!("documents"))), "{kinds:?}");
    assert!(kinds.contains(&("deleted".into(), json!("old.txt"), Value::Null)), "{kinds:?}");
    let journal = ok(&mut e, "sandbox.journal", json!({"id": hex}));
    assert_eq!(journal["total"], 3, "the journal is the history, the diff the result");
    let val = ok(&mut e, "sandbox.validate", json!({"id": hex}));
    assert_eq!((val["ok"].as_bool(), val["generation"].as_u64()), (Some(true), Some(3)));
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 3}))), "invalid_params", "no confirmation");
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 3, "confirm": "yes"}))), "invalid_params", "the ID typed out");
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 2, "confirm": hex}))), "stale_generation");
    assert_eq!(std::fs::read(fx.base().join("old.txt")).unwrap(), b"old", "nothing yet");
    let done = ok(&mut e, "sandbox.commit", json!({"id": hex, "generation": 3, "confirm": hex}));
    assert_eq!(done["state"], "committed");
    assert_eq!(std::fs::read(fx.base().join("new.txt")).unwrap(), b"new");
    assert!(!fx.base().join("old.txt").exists());
    assert!(fx.base().join("documents/readme.md").exists() && !fx.base().join("docs").exists());
    assert_eq!(std::fs::read(fx.t.path().join("trash/files/old.txt")).unwrap(), b"old", "deleted into the trash");
    assert!(fx.t.path().join("trash/info/old.txt.trashinfo").exists());
    let list = ok(&mut e, "sandbox.list", json!({}));
    assert_eq!(list["sandboxes"][0]["state"], "committed");
}

#[test]
fn conflicts_are_reported_with_reasons_and_refuse_the_commit() {
    let fx = Fx::new("sbo-conflict");
    let id = fx.agent(&fx.base(), |sb| {
        sb.write_file(&vp("a.txt"), &mut &b"sandbox"[..], &WriteOptions { replace: true, ..WriteOptions::default() }).unwrap();
    });
    std::fs::write(fx.base().join("a.txt"), b"edited in the base meanwhile").unwrap();
    let hex = id.as_hex();
    let mut e = fx.owner();
    let val = ok(&mut e, "sandbox.validate", json!({"id": hex}));
    assert_eq!(val["ok"], false);
    assert_eq!(val["conflicts"][0]["code"], "base_changed");
    assert_eq!(val["conflicts"][0]["path"], "a.txt");
    let r = run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 1, "confirm": hex}));
    assert_eq!(code(&r), "conflict");
    assert_eq!(r["error"]["details"]["conflicts"][0]["code"], "base_changed");
    assert_eq!(std::fs::read(fx.base().join("a.txt")).unwrap(), b"edited in the base meanwhile");
    assert_eq!(ok(&mut e, "sandbox.list", json!({}))["sandboxes"][0]["state"], "closed");
}

#[test]
fn discard_needs_the_confirmation_and_keeps_the_base() {
    let fx = Fx::new("sbo-discard");
    let id = fx.agent(&fx.base(), typical);
    let hex = id.as_hex();
    let mut e = fx.owner();
    assert_eq!(code(&run(&mut e, "sandbox.discard", json!({"id": hex, "confirm": "nope"}))), "invalid_params");
    ok(&mut e, "sandbox.discard", json!({"id": hex, "confirm": hex}));
    assert_eq!(std::fs::read(fx.base().join("old.txt")).unwrap(), b"old");
    assert!(fx.base().join("docs").exists() && !fx.base().join("new.txt").exists());
    assert_eq!(fx.store().info(id).unwrap().state.as_str(), "discarded");
    assert_eq!(code(&run(&mut e, "sandbox.diff", json!({"id": hex}))), "invalid_transition");
}

#[test]
fn a_sandbox_session_never_commits_or_discards_itself() {
    let fx = Fx::new("sbo-agent");
    let sb = Shared::new(fx.store().create(&raw(&fx.base()), &CreateOptions { quota: 256 << 20, label: None }).unwrap());
    let hex = sb.id().as_hex();
    let mut e = Engine::new(Context::headless_cli().with_sandbox_store(fx.store_dir.clone()).with_sandbox(sb.clone()));
    sb.with(|s| s.write_file(&vp("mine.txt"), &mut &b"x"[..], &WriteOptions::default())).unwrap();
    let diff = ok(&mut e, "sandbox.diff", json!({}));
    assert_eq!(diff["items"][0]["to_rel"], "mine.txt", "the agent sees the diff of its own sandbox");
    assert_eq!(ok(&mut e, "sandbox.diff", json!({"id": hex}))["total"], 1);
    assert_eq!(ok(&mut e, "sandbox.journal", json!({}))["total"], 1);
    let other = "0123456789abcdef0123456789abcdef";
    assert_eq!(code(&run(&mut e, "sandbox.diff", json!({"id": other}))), "policy_denied", "no other sandbox");
    for (cmd, params) in [
        ("sandbox.list", json!({})),
        ("sandbox.validate", json!({"id": hex})),
        ("sandbox.commit", json!({"id": hex, "generation": 1, "confirm": hex})),
        ("sandbox.discard", json!({"id": hex, "confirm": hex})),
        ("operation.recover", json!({"sandbox": hex})),
    ] {
        assert_eq!(code(&run(&mut e, cmd, params)), "policy_denied", "{cmd}");
    }
    let cmds = ok(&mut e, "list_commands", json!({}));
    for c in cmds["commands"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        if ["sandbox.list", "sandbox.validate", "sandbox.commit", "sandbox.discard"].contains(&id) {
            assert_eq!(c["available"], false, "{id}");
        }
        if ["sandbox.diff", "sandbox.journal"].contains(&id) {
            assert_eq!(c["available"], true, "{id}");
        }
    }
    assert!(!fx.base().join("mine.txt").exists());
}

#[test]
fn owner_commands_need_a_store_and_an_id() {
    let fx = Fx::new("sbo-nostore");
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "sandbox.list", json!({}))), "unsupported_context");
    let mut e = fx.owner();
    assert_eq!(code(&run(&mut e, "sandbox.validate", json!({}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "sandbox.validate", json!({"id": "nothex"}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "sandbox.validate", json!({"id": "0123456789abcdef0123456789abcdef"}))), "not_found");
    let id = fx.agent(&fx.base(), typical);
    assert_eq!(code(&run(&mut e, "operation.recover", json!({"sandbox": id.as_hex()}))), "invalid_transition", "nothing to recover");
}

#[test]
fn a_busy_sandbox_cannot_be_reviewed() {
    let fx = Fx::new("sbo-busy");
    let id = fx.agent(&fx.base(), typical);
    let writer = fx.store().open_sandbox(id, Mode::Write).unwrap();
    let mut e = fx.owner();
    let hex = id.as_hex();
    assert_eq!(code(&run(&mut e, "sandbox.validate", json!({"id": hex}))), "busy");
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 3, "confirm": hex}))), "busy");
    assert_eq!(ok(&mut e, "sandbox.diff", json!({"id": hex}))["total"], 3, "the diff reads without a lock");
    writer.close().unwrap();
    ok(&mut e, "sandbox.validate", json!({"id": hex}));
}

// ---------------------------------------------------------------- AT-FC-AP-05B: root + sandbox

fn policy(root: &Path, extra: &[&str]) -> AccessPolicy {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, rest) = AccessArgs::extract(a).unwrap();
    assert!(rest.is_empty());
    AccessPolicy::resolve(&args, root, LaunchKind::Local).unwrap().unwrap()
}

#[test]
fn a_restricted_owner_commits_only_within_its_write_scope() {
    let fx = Fx::new("sbo-root");
    fx.t.file("root/work/top.txt", b"top");
    fx.t.file("root/work/out/old.txt", b"old");
    fx.t.file("outside/x.txt", b"x");
    let root = fx.t.path().join("root");
    let work = root.join("work");
    let restricted = |fx: &Fx| {
        let p = Arc::new(policy(&root, &["--read-root", "./work", "--write-root", "./work/out"]));
        Engine::new(Context::headless_cli().with_sandbox_store(fx.store_dir.clone()).with_trash_dir(fx.t.path().join("trash-outside")).with_access(p))
    };
    // Changes outside the write scope: refused as conflicts, nothing changed.
    let id = fx.agent(&work, |sb| {
        write(sb, "out/new.txt", b"inside the scope");
        write(sb, "top2.txt", b"outside the scope");
    });
    let hex = id.as_hex();
    let mut e = restricted(&fx);
    let val = ok(&mut e, "sandbox.validate", json!({"id": hex}));
    assert_eq!(val["ok"], false);
    let c: Vec<(&str, &str)> =
        val["conflicts"].as_array().unwrap().iter().map(|c| (c["code"].as_str().unwrap(), c["path"].as_str().unwrap())).collect();
    assert_eq!(c, [("policy_denied", "top2.txt")]);
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": hex, "generation": 2, "confirm": hex}))), "conflict");
    assert!(!work.join("out/new.txt").exists() && !work.join("top2.txt").exists());
    // A deletion needs the trash, which lies outside this session's writable area.
    let id2 = fx.agent(&work, |sb| sb.remove(&vp("out/old.txt")).unwrap());
    let val = ok(&mut e, "sandbox.validate", json!({"id": id2.as_hex()}));
    assert_eq!(val["conflicts"][0]["code"], "trash_unavailable");
    // Within the scope it commits.
    let id3 = fx.agent(&work, |sb| write(sb, "out/fine.txt", b"fine"));
    ok(&mut e, "sandbox.commit", json!({"id": id3.as_hex(), "generation": 1, "confirm": id3.as_hex()}));
    assert_eq!(std::fs::read(work.join("out/fine.txt")).unwrap(), b"fine");
    // A sandbox over a base outside the root is not this session's to see or commit.
    let foreign = fx.agent(&fx.t.path().join("outside"), |sb| write(sb, "y.txt", b"y"));
    let listed: Vec<String> =
        ok(&mut e, "sandbox.list", json!({}))["sandboxes"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect();
    assert!(!listed.contains(&foreign.as_hex()), "{listed:?}");
    assert!(listed.contains(&hex));
    let fh = foreign.as_hex();
    assert_eq!(code(&run(&mut e, "sandbox.validate", json!({"id": fh}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": fh, "generation": 1, "confirm": fh}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "sandbox.discard", json!({"id": fh, "confirm": fh}))), "policy_denied");
    assert!(!fx.t.path().join("outside/y.txt").exists());
    // No host path of the base reaches a restricted session.
    let wire = run(&mut e, "sandbox.list", json!({})).to_string();
    assert!(!wire.contains(fx.t.path().to_str().unwrap()), "{wire}");
}

// ------------------------------------------- SB-T09: a base reached through a symbolic link

/// The base path a sandbox was created with passes through a symbolic link inside the root that
/// points outside it: textually below the root, really outside. A restricted owner neither sees
/// nor commits, discards or removes it (the base is checked by identity below the pinned root,
/// not by comparing paths).
#[test]
fn a_base_reached_through_a_symlink_is_outside_the_root() {
    let fx = Fx::new("sbo-symbase");
    fx.t.file("root/work/top.txt", b"top");
    fx.t.file("elsewhere/target/x.txt", b"x");
    let root = fx.t.path().join("root");
    std::os::unix::fs::symlink(fx.t.path().join("elsewhere/target"), root.join("work/link")).unwrap();
    // An unrestricted session created it over `root/work/link` (the link followed).
    let id = fx.agent(&root.join("work/link"), |sb| write(sb, "planted.txt", b"from the sandbox"));
    let hex = id.as_hex();
    let p = Arc::new(policy(&root, &["--read-root", "./work", "--write-root", "./work"]));
    let mut e = Engine::new(Context::headless_cli().with_sandbox_store(fx.store_dir.clone()).with_trash_dir(root.join("work/.trash")).with_access(p));
    let listed = ok(&mut e, "sandbox.list", json!({}))["sandboxes"].to_string();
    assert!(!listed.contains(&hex), "{listed}");
    for (cmd, params) in [
        ("sandbox.diff", json!({"id": hex})),
        ("sandbox.validate", json!({"id": hex})),
        ("sandbox.commit", json!({"id": hex, "generation": 1, "confirm": hex})),
        ("sandbox.discard", json!({"id": hex, "confirm": hex})),
        ("operation.recover", json!({"sandbox": hex})),
    ] {
        assert_eq!(code(&run(&mut e, cmd, params)), "policy_denied", "{cmd}");
    }
    assert!(!fx.t.path().join("elsewhere/target/planted.txt").exists(), "nothing written outside the root");
    assert_eq!(fx.store().info(id).unwrap().state.as_str(), "closed");
    // The same sandbox over the real path inside the root is fine for the same session.
    fx.t.dir("root/work/real");
    let inside = fx.agent(&root.join("work/real"), |sb| write(sb, "ok.txt", b"ok"));
    ok(&mut e, "sandbox.commit", json!({"id": inside.as_hex(), "generation": 1, "confirm": inside.as_hex()}));
    assert_eq!(std::fs::read(root.join("work/real/ok.txt")).unwrap(), b"ok");
}

// ------------------------------------------------------- what is left after the commit

#[test]
fn the_owner_removes_what_is_left_of_a_committed_or_discarded_sandbox() {
    let fx = Fx::new("sbo-remove");
    let id = fx.agent(&fx.base(), typical);
    let hex = id.as_hex();
    let mut e = fx.owner();
    assert_eq!(code(&run(&mut e, "sandbox.remove", json!({"id": hex, "confirm": hex}))), "invalid_transition", "closed: discard first");
    ok(&mut e, "sandbox.commit", json!({"id": hex, "generation": 3, "confirm": hex}));
    let used = |e: &mut Engine| ok(e, "sandbox.list", json!({}))["sandboxes"][0]["used"].as_u64().unwrap();
    assert!(used(&mut e) < 64 << 10, "the commit freed the overlay");
    assert_eq!(code(&run(&mut e, "sandbox.remove", json!({"id": hex}))), "invalid_params", "no confirmation");
    assert_eq!(code(&run(&mut e, "sandbox.remove", json!({"id": hex, "confirm": "yes"}))), "invalid_params");
    let r = ok(&mut e, "sandbox.remove", json!({"id": hex, "confirm": hex}));
    assert_eq!(r["removed"], true);
    assert!(ok(&mut e, "sandbox.list", json!({}))["sandboxes"].as_array().unwrap().is_empty());
    assert!(!fx.store_dir.join(&hex).exists());
    assert_eq!(std::fs::read(fx.base().join("new.txt")).unwrap(), b"new", "the result stays in the base");
    assert_eq!(code(&run(&mut e, "sandbox.remove", json!({"id": hex, "confirm": hex}))), "not_found");
    let d = fx.agent(&fx.base(), |sb| write(sb, "d.txt", b"d"));
    ok(&mut e, "sandbox.discard", json!({"id": d.as_hex(), "confirm": d.as_hex()}));
    ok(&mut e, "sandbox.remove", json!({"id": d.as_hex(), "confirm": d.as_hex()}));
    assert!(!fx.store_dir.join(d.as_hex()).exists());
    assert!(!fx.base().join("d.txt").exists());
}

#[test]
fn a_sandbox_session_cannot_remove_sandboxes() {
    let fx = Fx::new("sbo-agent-remove");
    let sb = Shared::new(fx.store().create(&raw(&fx.base()), &CreateOptions { quota: 256 << 20, label: None }).unwrap());
    let hex = sb.id().as_hex();
    let mut e = Engine::new(Context::headless_cli().with_sandbox_store(fx.store_dir.clone()).with_sandbox(sb.clone()));
    assert_eq!(code(&run(&mut e, "sandbox.remove", json!({"id": hex, "confirm": hex}))), "policy_denied");
    let cmds = ok(&mut e, "list_commands", json!({}));
    let c = cmds["commands"].as_array().unwrap().iter().find(|c| c["id"] == "sandbox.remove").cloned().expect("listed");
    assert_eq!(c["available"], false);
    assert!(fx.store_dir.join(&hex).exists());
}
