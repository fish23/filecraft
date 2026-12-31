//! D-54: F6, Alt+F9 and a sandbox merge a directory into an existing one of the same name.

use filecraft_engine::{Context, Engine};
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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

#[test]
fn unpacking_over_an_existing_directory_merges() {
    let t = TempDir::new("unpack-merge");
    t.file("src/app/a", b"new a");
    t.file("src/app/sub/b", b"new b");
    let mut e = Engine::new(Context::headless_cli());
    for (name, rule, a) in [("x.zip", "skip", "old a"), ("x.tar.gz", "overwrite", "new a")] {
        ok(&mut e, "archive.pack", json!({"sources": [loc(&t.path().join("src/app"))], "dest": loc(t.path()), "name": name}));
        let out = t.path().join(format!("out-{rule}"));
        t.file(format!("out-{rule}/app/a"), b"old a");
        t.file(format!("out-{rule}/app/sub/keep"), b"k");
        let r = ok(&mut e, "archive.unpack", json!({"source": loc(&t.path().join(name)), "dest": loc(&out), "on_collision": rule}));
        assert_eq!((r["state"].as_str(), r["failed"].as_array().map(Vec::len)), (Some("completed"), Some(0)), "{r}");
        assert_eq!(std::fs::read_to_string(out.join("app/a")).unwrap(), a);
        assert_eq!(std::fs::read_to_string(out.join("app/sub/b")).unwrap(), "new b");
        assert_eq!(std::fs::read_to_string(out.join("app/sub/keep")).unwrap(), "k");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1, "no staging directory left");
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn a_sandbox_merges_copies_and_moves() {
    let t = TempDir::new("sandbox-merge");
    for (p, c) in [("from/app/a", "new a"), ("from/app/sub/b", "new b"), ("to/app/a", "old a"), ("to/app/sub/keep", "k")] {
        t.file(format!("base/{p}"), c.as_bytes());
    }
    let store = Store::open(&t.path().join("state")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let raw = filecraft_platform::path_to_raw(&t.path().join("base"));
    let sb = Shared::new(store.create(&raw, &CreateOptions { quota: 64 << 20, label: None }).unwrap());
    let id = sb.id().as_hex();
    let mut e = Engine::new(Context::headless_cli().with_sandbox(sb.clone()));
    let at = |p: &str| json!({"kind": "sandbox", "id": id, "rel": p});
    let read = |e: &mut Engine, p: &str| run(e, "file.read", json!({"location": at(p)}))["data"]["text"].as_str().map(str::to_owned);
    let r = ok(&mut e, "file.copy", json!({"sources": [at("from/app")], "dest": at("to"), "on_collision": "skip"}));
    assert_eq!((r["state"].as_str(), r["skipped"].as_u64()), (Some("completed"), Some(1)), "{r}");
    assert_eq!(read(&mut e, "to/app/a").as_deref(), Some("old a"));
    assert_eq!(read(&mut e, "to/app/sub/b").as_deref(), Some("new b"));
    assert_eq!(read(&mut e, "from/app/a").as_deref(), Some("new a"), "a copy leaves the source");
    let r = ok(&mut e, "file.move", json!({"sources": [at("from/app")], "dest": at("to"), "on_collision": "overwrite"}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(read(&mut e, "to/app/a").as_deref(), Some("new a"));
    assert_eq!(read(&mut e, "to/app/sub/keep").as_deref(), Some("k"));
    assert_eq!(run(&mut e, "file.stat", json!({"location": at("from/app")}))["error"]["code"], "not_found", "the source is gone");
    assert_eq!(std::fs::read_to_string(t.path().join("base/to/app/a")).unwrap(), "old a", "the original is untouched");
}
