//! FC-FILE-01..04 (D-19): stat, ranged read (also inside archives), find, and writes that never
//! replace anything before commit.

use filecraft_engine::{Context, Engine};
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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

#[test]
fn stat_and_ranged_read_text_bytes_and_archives() {
    let t = TempDir::new("content");
    t.file("d/hello.txt", "Příliš žluťoučký".as_bytes());
    t.file("d/bin.dat", &[0xff, 0x00, 0x41]);
    let mut w = fc_zip::Writer::new();
    w.add("in/a.txt", b"inside the zip", fc_zip::Compression::Deflated).unwrap();
    t.file("d/z.zip", &w.finish().unwrap());
    let mut e = Engine::new(Context::headless_cli());
    let s = ok(&mut e, "file.stat", json!({"location": loc(&t.path().join("d/hello.txt"))}));
    assert_eq!(s["entry"]["kind"], "file");
    assert_eq!(s["entry"]["size"]["known"], "Příliš žluťoučký".len());
    let r = ok(&mut e, "file.read", json!({"location": loc(&t.path().join("d/hello.txt"))}));
    assert_eq!((r["text"].as_str(), r["eof"].as_bool()), (Some("Příliš žluťoučký"), Some(true)));
    let r = ok(&mut e, "file.read", json!({"location": loc(&t.path().join("d/hello.txt")), "offset": 0, "length": 2}));
    assert_eq!(r["bytes_hex"], "50c5", "a cut UTF-8 sequence comes as bytes, never lossy");
    assert_eq!(r["eof"], false);
    let r = ok(&mut e, "file.read", json!({"location": loc(&t.path().join("d/bin.dat"))}));
    assert_eq!(r["bytes_hex"], "ff0041");
    let inside = json!({"kind": "archive", "container": loc(&t.path().join("d/z.zip")), "entry": "/in/a.txt"});
    assert_eq!(ok(&mut e, "file.read", json!({"location": inside, "offset": 7}))["text"], "the zip");
    assert_eq!(ok(&mut e, "file.stat", json!({"location": inside}))["entry"]["size"]["known"], 14);
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": inside, "length": 2_000_000}))), "invalid_params", "1 MiB per call");
    assert_eq!(code(&run(&mut e, "file.stat", json!({"location": loc(&t.path().join("d/none"))}))), "not_found");
}

#[test]
fn find_by_mask_with_limits_and_archives_on_request() {
    let t = TempDir::new("find");
    t.file("r/a.txt", b"");
    t.file("r/sub/b.TXT", b"");
    t.file("r/sub/deep/c.log", b"");
    let mut w = fc_zip::Writer::new();
    w.add("inner.txt", b"x", fc_zip::Compression::Stored).unwrap();
    t.file("r/p.zip", &w.finish().unwrap());
    let mut e = Engine::new(Context::headless_cli());
    let names = |v: &Value| -> Vec<String> {
        let mut n: Vec<String> = v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["location"]["path"].as_str().or(r["location"]["entry"].as_str()).unwrap().rsplit('/').next().unwrap().to_owned())
            .collect();
        n.sort();
        n
    };
    let r = ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "mask": "*.txt"}));
    assert_eq!(names(&r), ["a.txt", "b.TXT"], "case-insensitive like TC");
    let r = ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "mask": "*.txt", "include_archives": true}));
    assert_eq!(names(&r), ["a.txt", "b.TXT", "inner.txt"]);
    let r = ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "mask": "*.txt;*.log", "max_depth": 1}));
    assert_eq!(names(&r), ["a.txt", "b.TXT"], "depth 1: c.log is deeper");
    let r = ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "limit": 2}));
    assert_eq!((r["results"].as_array().unwrap().len(), r["truncated"].as_bool()), (2, Some(true)));
}

#[test]
fn writes_create_overwrite_stream_and_check_expected() {
    let t = TempDir::new("write");
    t.dir("w");
    let target = t.path().join("w/new.txt");
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "file.write", json!({"location": loc(&target), "text": "first"}));
    assert_eq!(std::fs::read(&target).unwrap(), b"first");
    assert_eq!(code(&run(&mut e, "file.write", json!({"location": loc(&target), "text": "x"}))), "already_exists", "create never replaces");
    assert_eq!(
        code(&run(&mut e, "file.write", json!({"location": loc(&t.path().join("w/no/dir.txt")), "text": "x"}))),
        "not_found",
        "no implicit parents"
    );
    let stat = ok(&mut e, "file.stat", json!({"location": loc(&target)}))["entry"].clone();
    let expected = json!({"size": stat["size"]["known"], "modified_ns": stat["modified_ns"]["known"]});
    // Streamed overwrite; the target stays as it was until commit.
    let h = ok(&mut e, "file.write_begin", json!({"location": loc(&target), "mode": "overwrite", "expected": expected}))["handle"].clone();
    ok(&mut e, "file.write_chunk", json!({"handle": h, "text": "second "}));
    ok(&mut e, "file.write_chunk", json!({"handle": h, "bytes_hex": "ff00"}));
    assert_eq!(std::fs::read(&target).unwrap(), b"first", "not replaced before commit");
    ok(&mut e, "file.write_commit", json!({"handle": h}));
    assert_eq!(std::fs::read(&target).unwrap(), b"second \xff\x00");
    // The old fingerprint no longer matches.
    assert_eq!(
        code(&run(&mut e, "file.write", json!({"location": loc(&target), "mode": "overwrite", "text": "x", "expected": expected}))),
        "stale_generation"
    );
    // Abort leaves nothing behind.
    let h = ok(&mut e, "file.write_begin", json!({"location": loc(&t.path().join("w/aborted.txt"))}))["handle"].clone();
    ok(&mut e, "file.write_chunk", json!({"handle": h, "text": "x"}));
    ok(&mut e, "file.write_abort", json!({"handle": h}));
    let left: Vec<String> = std::fs::read_dir(t.path().join("w")).unwrap().map(|d| d.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["new.txt"], "no staging files, no aborted file");
    let zip_entry = json!({"kind": "archive", "container": loc(&t.path().join("w/new.txt")), "entry": "/x"});
    assert_eq!(code(&run(&mut e, "file.write", json!({"location": zip_entry, "text": "x"}))), "unsupported");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_reads_and_writes_exactly_what_its_policy_grants() {
    // Review step 2: writes of automation are enforced beneath the root handle, so they follow
    // the policy instead of being refused wholesale (release blocker FC-SEC-02 lifted).
    let t = TempDir::new("contentauto");
    t.file("r/root/a.txt", b"a");
    t.file("r/other/b.txt", b"b");
    t.dir("r/out");
    let mut e = Engine::new(automation(&t.path().join("r"), &["--read-root", "root", "--write-root", "out"]));
    let vloc = |p: &str| json!({"kind": "local", "path": p});
    assert_eq!(ok(&mut e, "file.read", json!({"location": vloc("/root/a.txt")}))["text"], "a");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": vloc("/other/b.txt")}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.write", json!({"location": vloc("/root/c.txt"), "text": "c"}))), "policy_denied");
    ok(&mut e, "file.write", json!({"location": vloc("/out/c.txt"), "text": "c"}));
    assert_eq!(std::fs::read(t.path().join("r/out/c.txt")).unwrap(), b"c");
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
