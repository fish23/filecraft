//! FC.08 step 3b: in an interactive sandbox session F5/F6 run as operations of the queue and a
//! collision asks like everywhere else (the dialog), about the sandbox path.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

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

fn state(e: &mut Engine, id: u64) -> String {
    ok(e, "operation.status", json!({"id": id}))["state"].as_str().unwrap().to_owned()
}

fn pump_until(e: &mut Engine, mut done: impl FnMut(&mut Engine) -> bool) {
    let start = Instant::now();
    loop {
        e.pump();
        if done(e) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_collision_in_the_sandbox_asks_and_the_answer_is_applied() {
    let t = TempDir::new("sbq-ask");
    t.file("base/a.txt", b"new");
    t.file("base/b.txt", b"bee");
    t.file("base/dst/a.txt", b"old");
    t.file("base/dst/b.txt", b"old bee");
    let store = Store::open(&t.path().join("state")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let raw = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let sb = Shared::new(store.create(&raw, &CreateOptions::default()).unwrap());
    let id = sb.id().as_hex();
    let loc = |rel: &str| json!({"kind": "sandbox", "id": id, "rel": rel});
    let mut e = Engine::new(Context::desktop().with_sandbox(sb.clone()));
    let r = ok(&mut e, "file.copy", json!({"sources": [loc("a.txt"), loc("b.txt")], "dest": loc("dst")}));
    assert_eq!(r["accepted"], true, "an operation of the queue: {r}");
    let op = r["operation_id"].as_u64().unwrap();
    pump_until(&mut e, |e| state(e, op).starts_with("waiting_decision"));
    let st = ok(&mut e, "operation.status", json!({"id": op}));
    let d = &st["decision"];
    assert_eq!(d["kind"], "collision");
    assert_eq!(d["subject"], loc("dst/a.txt"), "asks about the sandbox path");
    let options: Vec<&str> = d["options"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    for o in ["overwrite", "skip", "cancel"] {
        assert!(options.contains(&o), "{options:?}");
    }
    ok(&mut e, "operation.resolve_collision", json!({"id": op, "request_id": d["id"], "option": "overwrite"}));
    // Right after an answer the state may still say waiting while the old question is gone:
    // wait for the next question itself.
    let next = loc("dst/b.txt");
    pump_until(&mut e, |e| ok(e, "operation.status", json!({"id": op}))["decision"]["subject"] == next);
    let st = ok(&mut e, "operation.status", json!({"id": op}));
    let d = &st["decision"];
    assert_eq!(d["subject"], loc("dst/b.txt"));
    ok(&mut e, "operation.resolve_collision", json!({"id": op, "request_id": d["id"], "option": "skip"}));
    pump_until(&mut e, |e| state(e, op) == "completed");
    let read = |e: &mut Engine, rel: &str| ok(e, "file.read", json!({"location": loc(rel)}))["text"].as_str().unwrap().to_owned();
    assert_eq!(read(&mut e, "dst/a.txt"), "new");
    assert_eq!(read(&mut e, "dst/b.txt"), "old bee");
    let report = ok(&mut e, "operation.status", json!({"id": op}))["report"].clone();
    assert_eq!((report["copied"].as_u64(), report["skipped"].as_u64()), (Some(1), Some(1)), "{report}");
    assert_eq!(std::fs::read(t.path().join("base/dst/a.txt")).unwrap(), b"old", "the base is untouched");
    let r = ok(&mut e, "file.move", json!({"sources": [loc("a.txt")], "dest": loc("dst"), "on_collision": "fail"}));
    let op = r["operation_id"].as_u64().unwrap();
    pump_until(&mut e, |e| state(e, op) == "failed");
    let failed = &ok(&mut e, "operation.status", json!({"id": op}))["report"]["failed"][0];
    assert_eq!(failed["source"], loc("a.txt"), "failures name the sandbox location: {failed}");
    assert_eq!(failed["error"]["code"], "already_exists");
}
