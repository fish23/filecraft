//! FC.08 step 3a: a sandbox session (FC-SB-01, §5a.4). The panels show only the sandbox; F5–F8
//! and the content API change only its overlay; archives inside it are browsed and copied from;
//! nothing outside it is reachable (FC-SB-09) and nothing is ever launched (SB-T04, FC-SB-04);
//! `sandbox.inspect` tells the way back to the owner (FC-SB-12).
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use filecraft_engine::{Context, Engine};
use filecraft_model::Location;
use filecraft_sandbox::{CreateOptions, DiskReserve, Shared, Store};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn local(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

struct S {
    t: TempDir,
    sb: Arc<Shared>,
    e: Engine,
}

impl S {
    fn loc(&self, rel: &str) -> Value {
        json!({"kind": "sandbox", "id": self.sb.id().as_hex(), "rel": rel})
    }

    fn names(&mut self, rel: &str) -> Vec<String> {
        let l = self.loc(rel);
        ok(&mut self.e, "nav.goto", json!({"location": l}));
        let v = ok(&mut self.e, "nav.list", json!({}));
        let mut n: Vec<String> =
            v["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).filter(|n| n != "..").collect();
        n.sort();
        n
    }

    fn read(&mut self, rel: &str) -> String {
        let l = self.loc(rel);
        ok(&mut self.e, "file.read", json!({"location": l}))["text"].as_str().unwrap().to_owned()
    }

    fn base(&self) -> std::path::PathBuf {
        self.t.path().join("base")
    }
}

/// A base with files, a directory, a script and a ZIP; a sandbox over it; an engine in a sandbox
/// session that was also offered the launch capability (`launch_first`: before the sandbox).
fn session(tag: &str, launch_first: bool) -> S {
    let t = TempDir::new(tag);
    t.file("base/a.txt", b"alpha");
    t.file("base/docs/readme.md", b"# readme");
    let script = t.file("base/run.sh", format!("#!/bin/sh\ntouch '{}'\n", t.path().join("ran").display()).as_bytes());
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut w = fc_zip::Writer::new();
    w.add("in/x.txt", b"from the zip", fc_zip::Compression::Deflated).unwrap();
    t.file("base/z.zip", &w.finish().unwrap());
    let store = Store::open(&t.path().join("state")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let raw = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let sb = Shared::new(store.create(&raw, &CreateOptions { quota: 256 << 20, label: Some("night-01".into()) }).unwrap());
    let opener = vec![std::ffi::OsString::from("/bin/sh"), "-c".into(), format!("touch '{}'", t.path().join("ran").display()).into()];
    let ctx = if launch_first {
        Context::headless_cli().with_launch(opener).with_sandbox(sb.clone())
    } else {
        Context::headless_cli().with_sandbox(sb.clone()).with_launch(opener)
    };
    let mut e = Engine::new(ctx.with_trash_dir(t.path().join("trash")));
    let root = e.sandbox_root().expect("a sandbox session has a root");
    ok(&mut e, "nav.goto", json!({"location": root.to_json()}));
    S { t, sb, e }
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
fn the_panels_show_the_sandbox_and_nothing_else() {
    let mut s = session("sbe-nav", false);
    let before = digest(&s.base());
    assert_eq!(s.names("."), ["a.txt", "docs", "run.sh", "z.zip"]);
    let root = s.e.sandbox_root().unwrap();
    assert_eq!(s.e.display_location(&root), "/");
    let docs = Location::from_json(&s.loc("docs")).unwrap();
    assert_eq!(s.e.display_location(&docs), "/docs");
    assert_eq!(s.e.sandbox_label().as_deref(), Some("night-01"));
    assert_eq!(s.names("docs"), ["readme.md"]);
    let _ = run(&mut s.e, "nav.parent", json!({}));
    let _ = run(&mut s.e, "nav.parent", json!({}));
    let here = ok(&mut s.e, "nav.list", json!({}));
    let mut names: Vec<&str> = here["entries"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).filter(|n| *n != "..").collect();
    names.sort_unstable();
    assert_eq!(names, ["a.txt", "docs", "run.sh", "z.zip"], "the parent of the sandbox root is not reachable");
    let outside = s.t.path().join("base");
    assert_eq!(code(&run(&mut s.e, "nav.goto", json!({"location": local(&outside)}))), "policy_denied", "LIVE is not reachable");
    assert_eq!(code(&run(&mut s.e, "file.read", json!({"location": local(&outside.join("a.txt"))}))), "policy_denied");
    let in_live_zip = json!({"kind": "archive", "container": local(&outside.join("z.zip")), "entry": "/"});
    assert_eq!(code(&run(&mut s.e, "nav.goto", json!({"location": in_live_zip}))), "policy_denied");
    let other = json!({"kind": "sandbox", "id": "0123456789abcdef0123456789abcdef", "rel": "."});
    assert_eq!(code(&run(&mut s.e, "nav.goto", json!({"location": other}))), "policy_denied", "no other sandbox");
    let (a, dest) = (s.loc("a.txt"), local(s.t.path()));
    assert_eq!(code(&run(&mut s.e, "file.copy", json!({"sources": [a], "dest": dest}))), "policy_denied", "nothing leaves the sandbox");
    assert_eq!(digest(&s.base()), before);
}

#[test]
fn f7_f6_and_f8_change_only_the_overlay() {
    let mut s = session("sbe-ops", false);
    let before = digest(&s.base());
    let root = s.loc(".");
    ok(&mut s.e, "file.mkdir", json!({"parent": root, "name": "made"}));
    let a = s.loc("a.txt");
    ok(&mut s.e, "file.rename", json!({"source": a, "new_name": "b.txt"}));
    let docs = s.loc("docs");
    let r = ok(&mut s.e, "file.trash", json!({"sources": [docs]}));
    assert_eq!(r["state"], "completed", "{r}");
    let b = s.loc("b.txt");
    ok(&mut s.e, "file.delete", json!({"sources": [b], "confirm": true}));
    assert_eq!(s.names("."), ["made", "run.sh", "z.zip"]);
    assert_eq!(digest(&s.base()), before, "the base is untouched");
    assert!(!s.t.path().join("trash").exists(), "F8 in a sandbox does not use the trash");
    let i = ok(&mut s.e, "sandbox.inspect", json!({}));
    assert_eq!(i["generation"], 4);
}

#[test]
fn f5_and_f6_inside_the_sandbox() {
    let mut s = session("sbe-copy", false);
    let before = digest(&s.base());
    let root = s.loc(".");
    ok(&mut s.e, "file.mkdir", json!({"parent": root, "name": "dst"}));
    let (a, docs, dst) = (s.loc("a.txt"), s.loc("docs"), s.loc("dst"));
    let r = ok(&mut s.e, "file.copy", json!({"sources": [a, docs], "dest": dst}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(s.names("dst"), ["a.txt", "docs"]);
    assert_eq!(s.read("dst/docs/readme.md"), "# readme");
    assert_eq!(s.read("a.txt"), "alpha", "a copy keeps the source");
    let (copied, root) = (s.loc("dst/a.txt"), s.loc("."));
    let r = ok(&mut s.e, "file.move", json!({"sources": [copied], "dest": root}));
    assert_eq!(r["state"], "failed", "a.txt exists at the root: {r}");
    assert_eq!(r["failed"][0]["error"]["code"], "already_exists");
    let (docs, dst) = (s.loc("docs"), s.loc("dst"));
    let r = ok(&mut s.e, "file.copy", json!({"sources": [docs], "dest": dst, "on_collision": "skip"}));
    assert_eq!(r["skipped"], 1, "{r}");
    let (moved, root) = (s.loc("dst/docs"), s.loc("."));
    let r = ok(&mut s.e, "file.move", json!({"sources": [moved], "dest": root, "on_collision": "fail"}));
    assert_eq!(r["failed"][0]["error"]["code"], "already_exists", "{r}");
    let dst = s.loc("dst");
    ok(&mut s.e, "file.mkdir", json!({"parent": dst, "name": "docs-moved"}));
    let dst = s.loc("dst/docs-moved");
    ok(&mut s.e, "file.mkdir", json!({"parent": dst, "name": "x"}));
    let (docs, dst) = (s.loc("docs"), s.loc("dst/docs-moved"));
    let r = ok(&mut s.e, "file.move", json!({"sources": [docs], "dest": dst}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(s.names("dst/docs-moved"), ["docs", "x"]);
    assert!(!s.names(".").contains(&"docs".to_owned()));
    assert_eq!(digest(&s.base()), before);
}

#[test]
fn archives_in_the_sandbox_are_browsed_and_copied_from() {
    let mut s = session("sbe-zip", false);
    let zip_root = json!({"kind": "archive", "container": s.loc("z.zip"), "entry": "/"});
    ok(&mut s.e, "nav.goto", json!({"location": zip_root}));
    let v = ok(&mut s.e, "nav.list", json!({}));
    assert!(v["entries"].as_array().unwrap().iter().any(|e| e["name"] == "in"), "{v}");
    let entry = json!({"kind": "archive", "container": s.loc("z.zip"), "entry": "/in/x.txt"});
    assert_eq!(ok(&mut s.e, "file.read", json!({"location": entry.clone()}))["text"], "from the zip");
    let root = s.loc(".");
    let r = ok(&mut s.e, "file.copy", json!({"sources": [entry], "dest": root}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(s.read("x.txt"), "from the zip");
    assert!(!s.base().join("x.txt").exists());
}

#[test]
fn the_content_api_works_on_the_overlay() {
    let mut s = session("sbe-content", false);
    let w = s.loc("docs/w.txt");
    ok(&mut s.e, "file.write", json!({"location": w.clone(), "text": "written"}));
    assert_eq!(s.read("docs/w.txt"), "written");
    assert_eq!(code(&run(&mut s.e, "file.write", json!({"location": w.clone(), "text": "again"}))), "already_exists");
    ok(&mut s.e, "file.write", json!({"location": w.clone(), "text": "again", "mode": "overwrite"}));
    assert_eq!(s.read("docs/w.txt"), "again");
    assert_eq!(ok(&mut s.e, "file.stat", json!({"location": w}))["entry"]["size"]["known"], 5);
    assert!(!s.base().join("docs/w.txt").exists());
    let missing = s.loc("nope/w.txt");
    assert_eq!(code(&run(&mut s.e, "file.write", json!({"location": missing, "text": "x"}))), "not_found");
    let loc = Location::from_json(&s.loc("a.txt")).unwrap();
    assert_eq!(s.e.size_of(&loc), Some(5), "the viewer reads sandbox files too");
}

#[test]
fn nothing_is_ever_launched_in_a_sandbox_session() {
    for launch_first in [true, false] {
        let mut s = session("sbe-noexec", launch_first);
        assert!(!s.e.can_launch(), "the launch capability is gone whatever the order");
        let cmds = ok(&mut s.e, "list_commands", json!({}));
        for id in ["file.open", "file.edit", "file.open_with"] {
            let c = cmds["commands"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
            assert_eq!(c["available"], false, "{id}: {c}");
        }
        let (sh, a) = (s.loc("run.sh"), s.loc("a.txt"));
        assert_eq!(code(&run(&mut s.e, "file.open", json!({"location": sh.clone(), "confirmed": true}))), "policy_denied");
        assert_eq!(code(&run(&mut s.e, "file.open", json!({"location": a.clone()}))), "policy_denied", "no opener for documents either");
        assert_eq!(code(&run(&mut s.e, "file.edit", json!({"location": a.clone()}))), "policy_denied");
        assert_eq!(code(&run(&mut s.e, "file.open_with", json!({"location": sh, "argv": ["/bin/sh"]}))), "policy_denied");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!s.t.path().join("ran").exists(), "nothing ran");
    }
}

#[test]
fn inspect_tells_the_way_back_to_the_owner() {
    let mut s = session("sbe-inspect", false);
    let a = s.loc("a.txt");
    ok(&mut s.e, "file.rename", json!({"source": a, "new_name": "b.txt"}));
    let i = ok(&mut s.e, "sandbox.inspect", json!({}));
    let id = s.sb.id().as_hex();
    assert_eq!(i["id"], id.as_str());
    assert_eq!(i["label"], "night-01");
    assert_eq!(i["state"], "active");
    assert_eq!(i["generation"], 1);
    assert_eq!(i["quota"], 256u64 << 20);
    assert!(i["used"].as_u64().unwrap() > 0);
    assert_eq!(i["review_command"], format!("filecraft --review {id}"), "FC-SB-12");
    assert!(i.get("base").is_none() || i["base"].is_string(), "{i}");
}

#[test]
fn a_normal_session_has_no_sandbox() {
    let e = Engine::new(Context::headless_cli());
    assert!(e.sandbox().is_none() && e.sandbox_root().is_none() && e.sandbox_label().is_none());
    let mut e = e;
    assert_eq!(code(&run(&mut e, "sandbox.inspect", json!({}))), "unsupported_context");
}

// --- FC.08 step 3b ------------------------------------------------------------------------------

#[test]
fn streamed_writes_go_into_the_overlay() {
    let mut s = session("sbe-stream", false);
    let w = s.loc("docs/big.txt");
    let h = ok(&mut s.e, "file.write_begin", json!({"location": w.clone()}))["handle"].as_str().unwrap().to_owned();
    ok(&mut s.e, "file.write_chunk", json!({"handle": h, "text": "one "}));
    ok(&mut s.e, "file.write_chunk", json!({"handle": h, "text": "two"}));
    assert_eq!(code(&run(&mut s.e, "file.stat", json!({"location": w.clone()}))), "not_found", "invisible before commit");
    let r = ok(&mut s.e, "file.write_commit", json!({"handle": h}));
    assert_eq!(r["written"], 7);
    assert_eq!(s.read("docs/big.txt"), "one two");
    assert_eq!(code(&run(&mut s.e, "file.write_begin", json!({"location": w.clone()}))), "already_exists");
    let gone = s.loc("gone.txt");
    let h = ok(&mut s.e, "file.write_begin", json!({"location": gone.clone()}))["handle"].as_str().unwrap().to_owned();
    ok(&mut s.e, "file.write_chunk", json!({"handle": h, "text": "x"}));
    ok(&mut s.e, "file.write_abort", json!({"handle": h}));
    assert_eq!(code(&run(&mut s.e, "file.stat", json!({"location": gone}))), "not_found");
    let st = ok(&mut s.e, "file.stat", json!({"location": w.clone()}))["entry"].clone();
    let expected = json!({"size": 7, "modified_ns": st["modified_ns"]["known"]});
    let h = ok(&mut s.e, "file.write_begin", json!({"location": w.clone(), "mode": "overwrite", "expected": expected}))["handle"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(&mut s.e, "file.write_chunk", json!({"handle": h, "text": "new"}));
    ok(&mut s.e, "file.write", json!({"location": w.clone(), "text": "someone else", "mode": "overwrite"}));
    assert_eq!(code(&run(&mut s.e, "file.write_commit", json!({"handle": h}))), "stale_generation", "the file changed since begin");
    assert_eq!(s.read("docs/big.txt"), "someone else");
    assert!(!s.base().join("docs/big.txt").exists());
}

#[test]
fn unpack_and_pack_inside_the_sandbox() {
    let mut s = session("sbe-pack", false);
    let before = digest(&s.base());
    let (zip, root) = (s.loc("z.zip"), s.loc("."));
    let r = ok(&mut s.e, "archive.unpack", json!({"source": zip, "dest": root, "subdir": true}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(s.read("z/in/x.txt"), "from the zip");
    let (docs, a, root) = (s.loc("docs"), s.loc("a.txt"), s.loc("."));
    let r = ok(&mut s.e, "archive.pack", json!({"sources": [docs, a], "dest": root, "name": "out.zip"}));
    assert_eq!(r["state"], "completed", "{r}");
    let inside = json!({"kind": "archive", "container": s.loc("out.zip"), "entry": "/docs/readme.md"});
    assert_eq!(ok(&mut s.e, "file.read", json!({"location": inside}))["text"], "# readme");
    let (docs, root) = (s.loc("docs"), s.loc("."));
    let r = ok(&mut s.e, "archive.pack", json!({"sources": [docs], "dest": root, "name": "out.tar.gz"}));
    assert_eq!(r["state"], "completed", "{r}");
    let inside = json!({"kind": "archive", "container": s.loc("out.tar.gz"), "entry": "/docs/readme.md"});
    assert_eq!(ok(&mut s.e, "file.read", json!({"location": inside}))["text"], "# readme");
    let (docs, root) = (s.loc("docs"), s.loc("."));
    assert_eq!(code(&run(&mut s.e, "archive.pack", json!({"sources": [docs], "dest": root, "name": "out.zip"}))), "already_exists");
    assert_eq!(digest(&s.base()), before);
}

#[test]
fn multi_rename_and_its_undo_in_the_sandbox() {
    let mut s = session("sbe-mren", false);
    let before = digest(&s.base());
    s.names(".");
    let p = ok(&mut s.e, "rename.preview", json!({"names": ["a.txt", "run.sh"], "spec": {"search": "a", "replace": "b"}}));
    assert_eq!(p["valid"], 2, "{p}");
    let r = ok(&mut s.e, "rename.apply", json!({"token": p["token"]}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(s.names("."), ["b.txt", "docs", "run.sh", "z.zip"], "run.sh has no a and keeps its name");
    assert_eq!(s.read("b.txt"), "alpha");
    let i = ok(&mut s.e, "sandbox.inspect", json!({}));
    assert_eq!(i["generation"], 1, "one batch, one change");
    ok(&mut s.e, "rename.apply", json!({"undo": true}));
    assert_eq!(s.names("."), ["a.txt", "docs", "run.sh", "z.zip"]);
    assert_eq!(digest(&s.base()), before);
}

// ------------------------------------------------------------ SB-T09: hostile input

/// One ustar header (enough for the hostile archives below).
fn tar_member(out: &mut Vec<u8>, name: &[u8], data: &[u8], typeflag: u8, link: &[u8]) {
    let octal = |field: &mut [u8], v: u64| {
        let s = format!("{v:0width$o}", width = field.len() - 1);
        field[..s.len()].copy_from_slice(s.as_bytes());
    };
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], data.len() as u64);
    octal(&mut h[136..148], 1_700_000_000);
    h[156] = typeflag;
    h[157..157 + link.len()].copy_from_slice(link);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

/// Unpacking a hostile archive inside the sandbox: `..` names, absolute names, a symbolic link
/// and a name through it, a hard link, a FIFO. Nothing lands outside the overlay, nothing goes
/// through the link, the base and everything around it stay as they were.
#[test]
fn a_hostile_archive_unpacks_only_into_the_overlay() {
    let mut s = session("sbe-hostile-tar", false);
    let target = s.t.dir("outside");
    let mut tar = Vec::new();
    tar_member(&mut tar, b"../evil.txt", b"x", b'0', b"");
    tar_member(&mut tar, b"/abs.txt", b"abs", b'0', b"");
    tar_member(&mut tar, b"ok/../../evil2.txt", b"x", b'0', b"");
    tar_member(&mut tar, b"good.txt", b"good", b'0', b"");
    tar_member(&mut tar, b"link", b"", b'2', target.to_str().unwrap().as_bytes());
    tar_member(&mut tar, b"link/pwned.txt", b"x", b'0', b"");
    tar_member(&mut tar, b"hard", b"", b'1', b"good.txt");
    tar_member(&mut tar, b"fifo", b"", b'6', b"");
    tar.resize(tar.len() + 1024, 0);
    // The archive is the agent's own file in the overlay.
    let (dest, name) = (s.loc("."), s.loc("h.tar"));
    let tar_text: String = tar.iter().map(|b| format!("{b:02x}")).collect();
    ok(&mut s.e, "file.write", json!({"location": name, "bytes_hex": tar_text, "mode": "create"}));
    let base_before = digest(&s.base());
    let around_before: Vec<String> = std::fs::read_dir(s.t.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    let src = s.loc("h.tar");
    let _ = run(&mut s.e, "archive.unpack", json!({"source": src, "dest": dest, "on_collision": "skip"}));
    let top = s.names(".");
    assert!(top.contains(&"good.txt".to_owned()) && top.contains(&"abs.txt".to_owned()), "{top:?}");
    for bad in ["evil.txt", "evil2.txt", "link", "fifo"] {
        assert!(!top.contains(&bad.to_owned()), "{bad} in {top:?}");
    }
    assert_eq!(s.read("good.txt"), "good");
    assert_eq!(digest(&s.base()), base_before, "the base is untouched");
    assert!(std::fs::read_dir(&target).unwrap().next().is_none(), "nothing written through the link");
    let mut around: Vec<String> = std::fs::read_dir(s.t.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    let mut before = around_before;
    around.sort();
    before.sort();
    assert_eq!(around, before, "nothing appeared next to the base");
}

/// Locations and names that try to leave the sandbox are refused without effect.
#[test]
fn hostile_sandbox_locations_and_names_are_refused() {
    let mut s = session("sbe-hostile-loc", false);
    let base_before = digest(&s.base());
    let hex = s.sb.id().as_hex();
    for rel in ["../escape.txt", "/escape.txt", "docs/../../escape.txt", "docs//x.txt", "docs/./x.txt", "docs/"] {
        let l = json!({"kind": "sandbox", "id": hex, "rel": rel});
        let r = run(&mut s.e, "file.write", json!({"location": l, "text": "x", "mode": "create"}));
        assert!(["invalid_params", "policy_denied"].contains(&code(&r).as_str()), "{rel}: {r}");
    }
    let root = s.loc(".");
    for name in ["..", ".", "a/b", "../up", ""] {
        let r = run(&mut s.e, "file.mkdir", json!({"parent": root, "name": name}));
        assert!(["invalid_params", "policy_denied", "already_exists"].contains(&code(&r).as_str()), "mkdir {name:?}: {r}");
        let a = s.loc("a.txt");
        let r = run(&mut s.e, "file.rename", json!({"source": a, "new_name": name}));
        assert!(code(&r) != "<ok>", "rename to {name:?}: {r}");
    }
    let other = json!({"kind": "sandbox", "id": "0123456789abcdef0123456789abcdef", "rel": "x.txt"});
    assert_eq!(code(&run(&mut s.e, "file.write", json!({"location": other, "text": "x", "mode": "create"}))), "policy_denied");
    assert_eq!(digest(&s.base()), base_before);
    assert!(!s.t.path().join("escape.txt").exists() && !s.t.path().join("up").exists());
    let mut top = s.names(".");
    top.sort();
    assert_eq!(top, ["a.txt", "docs", "run.sh", "z.zip"], "the overlay is unchanged too");
}
