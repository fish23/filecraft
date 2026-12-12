//! FC.10 step 1a: Change Review in the engine (FC-SBCR-01/02/04/07/08, SB-CR-T01/T02/T06/T07/T08).
//! The owner reviews one sandbox: the left panel is the live ORIGINAL (the base), the right one
//! the SANDBOX (merged view); both are read-only, navigation follows the relative path and stays
//! inside the two roots, commit and discard apply to the whole sandbox and end the review, and
//! closing it brings the earlier panels and tabs back. `review.*` needs a user interface.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};

use filecraft_engine::{Context, Engine};
use filecraft_model::{RawPath, SandboxId};
use filecraft_sandbox::{CreateOptions, DiskReserve, Mode, Store, VPath, WriteOptions};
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

fn local(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

struct Fx {
    t: TempDir,
    store_dir: PathBuf,
    id: SandboxId,
}

impl Fx {
    /// A base; a sandbox over it where the agent created `new.txt`, deleted `old.txt` and
    /// renamed `docs` to `documents`.
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        t.file("base/a.txt", b"alpha");
        t.file("base/old.txt", b"old");
        t.file("base/docs/readme.md", b"# readme");
        let store_dir = t.path().join("state");
        let store = Store::open(&store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
        let mut sb = store.create(&raw(&t.path().join("base")), &CreateOptions { quota: 256 << 20, label: Some("night-01".into()) }).unwrap();
        sb.write_file(&vp("new.txt"), &mut &b"new"[..], &WriteOptions::default()).unwrap();
        sb.remove(&vp("old.txt")).unwrap();
        sb.rename(&vp("docs"), &vp("documents")).unwrap();
        let id = sb.id();
        sb.close().unwrap();
        Fx { t, store_dir, id }
    }

    fn base(&self) -> PathBuf {
        self.t.path().join("base")
    }

    fn hex(&self) -> String {
        self.id.as_hex()
    }

    fn store(&self) -> Store {
        Store::open(&self.store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 })
    }

    /// The owner's interactive session (a user interface, synchronous listings).
    fn owner(&self) -> Engine {
        Engine::new(Context::desktop().synchronous().with_sandbox_store(self.store_dir.clone()).with_trash_dir(self.t.path().join("trash")))
    }

    fn sandbox(&self, rel: &str) -> Value {
        json!({"kind": "sandbox", "id": self.hex(), "rel": rel})
    }

    fn open(&self, e: &mut Engine) -> Value {
        ok(e, "review.open", json!({"id": self.hex()}))
    }
}

fn names(e: &mut Engine, panel: &str) -> Vec<String> {
    let v = ok(e, "nav.list", json!({"target": {"panel": panel}}));
    let mut n: Vec<String> = v["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).filter(|n| n != "..").collect();
    n.sort();
    n
}

fn tab_location(e: &mut Engine, panel: usize) -> Value {
    let s = ok(e, "session.inspect", json!({}));
    s["panels"][panel]["tabs"][0]["location"].clone()
}

fn digest(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(digest(&p));
        } else {
            out.push((p.display().to_string(), std::fs::read(&p).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn review_opens_original_left_and_sandbox_right_and_changes_nothing() {
    let fx = Fx::new("rv-open");
    let before = digest(&fx.base());
    let mut e = fx.owner();
    let r = fx.open(&mut e);
    assert_eq!(r["id"], fx.hex().as_str());
    assert_eq!(r["filter"], "all");
    assert_eq!(r["sandbox"]["label"], "night-01");
    assert!(r["sandbox"]["quota"].is_object() || r["sandbox"]["quota_bytes"].is_u64() || r["sandbox"]["quota"].is_u64(), "{r}");
    assert_eq!(tab_location(&mut e, 0), local(&fx.base()), "left = the live original");
    assert_eq!(tab_location(&mut e, 1)["kind"], "sandbox", "right = the sandbox");
    assert_eq!(names(&mut e, "left"), ["a.txt", "docs", "old.txt"]);
    assert_eq!(names(&mut e, "right"), ["a.txt", "documents", "new.txt"], "the merged view: created, renamed, deleted gone");
    assert_eq!(code(&run(&mut e, "review.open", json!({"id": fx.hex()}))), "invalid_transition", "one review at a time");
    assert_eq!(digest(&fx.base()), before);
}

#[test]
fn both_panels_are_read_only_but_the_owner_can_still_validate() {
    let fx = Fx::new("rv-ro");
    let before = digest(&fx.base());
    let mut e = fx.owner();
    fx.open(&mut e);
    let a = local(&fx.base().join("a.txt"));
    let sb_new = fx.sandbox("new.txt");
    for (command, params) in [
        ("file.copy", json!({"sources": [a.clone()], "dest": local(&fx.base().join("docs"))})),
        ("file.move", json!({"sources": [a.clone()], "dest": local(&fx.base().join("docs"))})),
        ("file.mkdir", json!({"parent": local(&fx.base()), "name": "x"})),
        ("file.delete", json!({"sources": [a.clone()]})),
        ("file.trash", json!({"sources": [a.clone()]})),
        ("file.write", json!({"location": local(&fx.base().join("w.txt")), "text": "x"})),
        ("file.copy", json!({"sources": [sb_new.clone()], "dest": local(&fx.base())})),
        ("file.delete", json!({"sources": [sb_new]})),
        ("file.open", json!({"location": a})),
        ("panel.swap", json!({})),
        ("session.save", json!({})),
    ] {
        assert_eq!(code(&run(&mut e, command, params)), "policy_denied", "{command} must be denied while reviewing");
    }
    assert_eq!(digest(&fx.base()), before);
    let v = ok(&mut e, "sandbox.validate", json!({"id": fx.hex()}));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(names(&mut e, "right"), ["a.txt", "documents", "new.txt"], "validating leaves the review as it was");
}

#[test]
fn navigation_follows_the_relative_path_and_stays_inside_the_two_roots() {
    let fx = Fx::new("rv-sync");
    let before = digest(&fx.base());
    let mut e = fx.owner();
    fx.open(&mut e);
    // `documents` exists only in the sandbox: the original shows an unambiguous empty state.
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": fx.sandbox("documents")}));
    assert_eq!(names(&mut e, "right"), ["readme.md"]);
    let left = ok(&mut e, "nav.list", json!({"target": {"panel": "left"}}));
    assert_eq!(left["missing"], true, "{left}");
    assert_eq!(left["entries"], json!([]));
    assert_eq!(tab_location(&mut e, 0), local(&fx.base().join("documents")), "the counterpart is named, nothing is created");
    // `docs` exists only in the original.
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": local(&fx.base().join("docs"))}));
    assert_eq!(names(&mut e, "left"), ["readme.md"]);
    assert_eq!(ok(&mut e, "nav.list", json!({"target": {"panel": "right"}}))["missing"], true);
    // Back to the root on one side: both are at their roots.
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": local(&fx.base())}));
    assert_eq!(tab_location(&mut e, 1), fx.sandbox("."));
    // Nothing outside the two roots, no other sandbox.
    let outside = fx.t.path();
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": local(outside)}))), "policy_denied");
    let other = json!({"kind": "sandbox", "id": "0123456789abcdef0123456789abcdef", "rel": "."});
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": other}))), "policy_denied");
    for panel in ["left", "right"] {
        let _ = run(&mut e, "nav.parent", json!({"target": {"panel": panel}}));
        let _ = run(&mut e, "nav.parent", json!({"target": {"panel": panel}}));
    }
    assert_eq!(tab_location(&mut e, 0), local(&fx.base()), "the parent of a root is not reachable");
    assert_eq!(tab_location(&mut e, 1), fx.sandbox("."));
    assert_eq!(digest(&fx.base()), before);
}

#[test]
fn the_filter_is_all_or_changes_and_sets_the_default_of_the_diff() {
    let fx = Fx::new("rv-filter");
    let mut e = fx.owner();
    assert_eq!(code(&run(&mut e, "review.filter_set", json!({"filter": "changes"}))), "invalid_transition", "only while reviewing");
    fx.open(&mut e);
    assert_eq!(code(&run(&mut e, "review.filter_set", json!({"filter": "some"}))), "invalid_params");
    let all = ok(&mut e, "sandbox.diff", json!({"id": fx.hex()}));
    assert_eq!(ok(&mut e, "review.filter_set", json!({"filter": "changes"}))["filter"], "changes");
    let changes = ok(&mut e, "sandbox.diff", json!({"id": fx.hex()}));
    assert_eq!(changes["counts"], json!({"created": 1, "modified": 0, "renamed": 1, "deleted": 1, "unchanged": 0}));
    assert!(all["total"].as_u64() >= changes["total"].as_u64(), "{all} {changes}");
}

#[test]
fn a_working_agent_keeps_the_review_waiting_and_a_late_one_stales_the_commit() {
    let fx = Fx::new("rv-race");
    let mut e = fx.owner();
    let writer = fx.store().open_sandbox(fx.id, Mode::Write).unwrap();
    let panels = ok(&mut e, "session.inspect", json!({}))["panels"].clone();
    let busy = run(&mut e, "review.open", json!({"id": fx.hex()}));
    assert_eq!(code(&busy), "busy", "{busy}");
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["panels"], panels, "no review was entered");
    drop(writer);
    fx.open(&mut e);
    let val = ok(&mut e, "sandbox.validate", json!({"id": fx.hex()}));
    let generation = val["generation"].as_u64().unwrap();
    // The agent comes back and writes during the review: the validated generation is stale.
    let mut late = fx.store().open_sandbox(fx.id, Mode::Write).unwrap();
    late.write_file(&vp("late.txt"), &mut &b"late"[..], &WriteOptions::default()).unwrap();
    late.close().unwrap();
    let before = digest(&fx.base());
    let r = run(&mut e, "sandbox.commit", json!({"id": fx.hex(), "generation": generation, "confirm": fx.hex()}));
    assert_ne!(code(&r), "<ok>", "a commit of a stale generation is refused: {r}");
    assert_eq!(digest(&fx.base()), before, "nothing was applied");
}

#[test]
fn commit_applies_the_whole_sandbox_and_ends_the_review() {
    let fx = Fx::new("rv-commit");
    let mut e = fx.owner();
    fx.open(&mut e);
    let val = ok(&mut e, "sandbox.validate", json!({"id": fx.hex()}));
    assert_eq!(code(&run(&mut e, "sandbox.commit", json!({"id": fx.hex(), "generation": val["generation"], "confirm": "nope"}))), "invalid_params");
    let r = ok(&mut e, "sandbox.commit", json!({"id": fx.hex(), "generation": val["generation"], "confirm": fx.hex()}));
    assert_eq!(r["state"], "committed", "{r}");
    assert_eq!(r["review_closed"], true);
    assert!(fx.base().join("new.txt").exists() && fx.base().join("documents/readme.md").exists() && !fx.base().join("old.txt").exists());
    assert_eq!(code(&run(&mut e, "review.close", json!({}))), "invalid_transition", "the review ended with the commit");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": local(&fx.base()), "name": "x"}))), "<ok>", "ordinary work is possible again");
}

#[test]
fn discard_ends_the_review_and_leaves_the_base() {
    let fx = Fx::new("rv-discard");
    let before = digest(&fx.base());
    let mut e = fx.owner();
    fx.open(&mut e);
    let r = ok(&mut e, "sandbox.discard", json!({"id": fx.hex(), "confirm": fx.hex()}));
    assert_eq!(r["review_closed"], true, "{r}");
    assert_eq!(digest(&fx.base()), before);
    assert_eq!(code(&run(&mut e, "review.close", json!({}))), "invalid_transition");
}

#[test]
fn closing_the_review_brings_the_earlier_panels_and_tabs_back() {
    let fx = Fx::new("rv-restore");
    let mut e = fx.owner();
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": local(&fx.base().join("docs"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": local(fx.t.path())}));
    ok(&mut e, "tab.open", json!({"target": {"panel": "right"}, "location": local(&fx.base())}));
    let before = ok(&mut e, "session.inspect", json!({}));
    fx.open(&mut e);
    assert_eq!(ok(&mut e, "session.inspect", json!({}))["panels"][1]["tabs"].as_array().unwrap().len(), 1, "one tab per panel in a review");
    ok(&mut e, "review.close", json!({}));
    let after = ok(&mut e, "session.inspect", json!({}));
    // Listings are refreshed (a new generation); where everything is, is what comes back.
    let shape = |s: &Value| -> Vec<(Value, Vec<Value>)> {
        s["panels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["active_tab"].clone(), p["tabs"].as_array().unwrap().iter().map(|t| t["location"].clone()).collect()))
            .collect()
    };
    assert_eq!(shape(&after), shape(&before), "locations, tabs and the active tab are back");
    assert_eq!(code(&run(&mut e, "review.close", json!({}))), "invalid_transition");
}

#[test]
fn review_needs_an_interactive_owner() {
    let fx = Fx::new("rv-ctx");
    let mut headless = Engine::new(Context::headless_cli().with_sandbox_store(fx.store_dir.clone()));
    assert_eq!(code(&run(&mut headless, "review.open", json!({"id": fx.hex()}))), "unsupported_context");
    let mut no_id = fx.owner();
    assert_eq!(code(&run(&mut no_id, "review.open", json!({}))), "invalid_params");
    assert_eq!(code(&run(&mut no_id, "review.open", json!({"id": "0123456789abcdef0123456789abcdef"}))), "not_found");
}
