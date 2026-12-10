//! AT-FC-FS-10, AT-FC-FS-08, AT-FC-ARC-03, AT-CMD-operation.*: foreground/background operations,
//! sequential queue, conflict serialisation, decisions without blocking others, pause/resume,
//! cancel, reorder. Desktop context (background workers).

use std::time::{Duration, Instant};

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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn status(e: &mut Engine, id: u64) -> Value {
    ok(e, "operation.status", json!({"id": id}))
}

fn state(e: &mut Engine, id: u64) -> String {
    status(e, id)["state"].as_str().unwrap().to_owned()
}

/// Pumps until `done` or timeout; returns all events.
fn pump_until(e: &mut Engine, mut done: impl FnMut(&mut Engine) -> bool) -> Vec<Value> {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(e.pump());
        if done(e) {
            return events;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out; events: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn copy(e: &mut Engine, src: &std::path::Path, dest: &std::path::Path, extra: Value) -> u64 {
    let mut params = json!({"sources": [loc(src)], "dest": loc(dest)});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let r = ok(e, "file.copy", params);
    assert_eq!(r["accepted"], true);
    r["operation_id"].as_u64().unwrap()
}

/// An operation that stops at a collision question and blocks its lane until answered.
fn blocker(e: &mut Engine, t: &TempDir, dest: &std::path::Path) -> u64 {
    let src = t.file("blocker/same.txt", b"new");
    std::fs::write(dest.join("same.txt"), b"old").unwrap();
    let id = copy(e, &src, dest, json!({"start": "queue"}));
    pump_until(e, |e| state(e, id) == "waiting_decision_running");
    id
}

#[test]
fn background_copy_returns_a_handle_and_completes_through_events() {
    let t = TempDir::new("qbg");
    let src = t.file("src/a.txt", b"A");
    let dest = t.dir("dest");
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&dest)}));
    let id = copy(&mut e, &src, &dest, json!({"mode": "background"}));
    let events = pump_until(&mut e, |e| state(e, id) == "completed");
    assert!(events.iter().any(|ev| ev["event"] == "operation" && ev["id"] == id));
    assert_eq!(status(&mut e, id)["mode"], "background");
    assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"A");
    pump_until(&mut e, |e| ok(e, "nav.list", json!({"target": {"panel": "right"}}))["total"] == 1);
}

#[test]
fn a_collision_question_is_an_event_and_its_answer_resumes_the_operation() {
    let t = TempDir::new("qdec");
    let dest = t.dir("dest");
    let mut e = Engine::new(Context::desktop());
    let id = blocker(&mut e, &t, &dest);
    let st = status(&mut e, id);
    let req = &st["decision"];
    assert_eq!(req["kind"], "collision");
    let bad = run(&mut e, "operation.resolve_collision", json!({"id": id, "request_id": req["id"], "option": "explode"}));
    assert_eq!(bad["error"]["code"], "invalid_params");
    ok(&mut e, "operation.resolve_collision", json!({"id": id, "request_id": req["id"], "option": "overwrite"}));
    pump_until(&mut e, |e| state(e, id) == "completed");
    assert_eq!(std::fs::read(dest.join("same.txt")).unwrap(), b"new");
}

#[test]
fn the_queue_runs_one_operation_at_a_time() {
    let t = TempDir::new("qseq");
    let dest = t.dir("dest");
    let other = t.dir("other");
    let mut e = Engine::new(Context::desktop());
    let first = blocker(&mut e, &t, &dest);
    let second = copy(&mut e, &t.file("q2/b.txt", b"B"), &other, json!({"start": "queue"}));
    std::thread::sleep(Duration::from_millis(150));
    e.pump();
    assert_eq!(state(&mut e, second), "queued", "the queue waits for the operation ahead");
    let req = status(&mut e, first)["decision"]["id"].clone();
    ok(&mut e, "operation.resolve_collision", json!({"id": first, "request_id": req, "option": "skip"}));
    pump_until(&mut e, |e| state(e, first) == "completed" && state(e, second) == "completed");
}

#[test]
fn operations_on_overlapping_paths_never_run_together_but_others_do() {
    let t = TempDir::new("qconf");
    let dest = t.dir("dest");
    let elsewhere = t.dir("elsewhere");
    let mut e = Engine::new(Context::desktop());
    let src = t.file("c1/same.txt", b"new");
    std::fs::write(dest.join("same.txt"), b"old").unwrap();
    let waiting = copy(&mut e, &src, &dest, json!({"start": "now"}));
    pump_until(&mut e, |e| state(e, waiting) == "waiting_decision_running");
    let conflicting = copy(&mut e, &t.file("c2/x.txt", b"X"), &dest, json!({"start": "now"}));
    let independent = copy(&mut e, &t.file("c3/y.txt", b"Y"), &elsewhere, json!({"start": "now"}));
    pump_until(&mut e, |e| state(e, independent) == "completed");
    assert_eq!(state(&mut e, conflicting), "queued", "same destination as a running operation");
    let req = status(&mut e, waiting)["decision"]["id"].clone();
    ok(&mut e, "operation.resolve_collision", json!({"id": waiting, "request_id": req, "option": "skip"}));
    pump_until(&mut e, |e| state(e, conflicting) == "completed");
}

#[test]
fn pause_resume_and_cancel() {
    let t = TempDir::new("qpause");
    let dest = t.dir("dest");
    let other = t.dir("other");
    let mut e = Engine::new(Context::desktop());
    let first = blocker(&mut e, &t, &dest);
    let held = copy(&mut e, &t.file("p2/b.txt", b"B"), &other, json!({"start": "queue"}));
    let dropped = copy(&mut e, &t.file("p3/c.txt", b"C"), &other, json!({"start": "queue"}));
    ok(&mut e, "operation.pause", json!({"id": held}));
    ok(&mut e, "operation.cancel", json!({"id": dropped}));
    ok(&mut e, "operation.pause", json!({"id": first}));
    let req = status(&mut e, first)["decision"]["id"].clone();
    ok(&mut e, "operation.resolve_collision", json!({"id": first, "request_id": req, "option": "overwrite"}));
    pump_until(&mut e, |e| state(e, first) == "paused" || state(e, first) == "completed");
    assert_eq!(state(&mut e, dropped), "cancelled");
    assert!(!other.join("c.txt").exists());
    std::thread::sleep(Duration::from_millis(100));
    e.pump();
    assert_eq!(status(&mut e, held)["paused"], true);
    assert_eq!(state(&mut e, held), "queued", "a paused queued operation does not start");
    ok(&mut e, "operation.resume", json!({"id": first}));
    ok(&mut e, "operation.resume", json!({"id": held}));
    pump_until(&mut e, |e| state(e, first) == "completed" && state(e, held) == "completed");
    assert_eq!(std::fs::read(other.join("b.txt")).unwrap(), b"B");
}

#[test]
fn queue_order_can_change_and_mode_can_switch() {
    let t = TempDir::new("qorder");
    let dest = t.dir("dest");
    let other = t.dir("other");
    let mut e = Engine::new(Context::desktop());
    let first = blocker(&mut e, &t, &dest);
    let a = copy(&mut e, &t.file("o1/a", b"a"), &other, json!({"start": "queue"}));
    let b = copy(&mut e, &t.file("o2/b", b"b"), &other, json!({"start": "queue"}));
    ok(&mut e, "operation.reorder", json!({"id": b, "index": 0}));
    let list = ok(&mut e, "operation.list", json!({}));
    let queued: Vec<u64> =
        list["operations"].as_array().unwrap().iter().filter(|o| o["state"] == "queued").map(|o| o["id"].as_u64().unwrap()).collect();
    assert_eq!(queued, [b, a]);
    ok(&mut e, "operation.set_mode", json!({"id": a, "mode": "background"}));
    assert_eq!(status(&mut e, a)["mode"], "background");
    assert_eq!(run(&mut e, "operation.set_mode", json!({"id": a, "mode": "sideways"}))["error"]["code"], "invalid_params");
    let req = status(&mut e, first)["decision"]["id"].clone();
    ok(&mut e, "operation.resolve_collision", json!({"id": first, "request_id": req, "option": "skip"}));
    let events = pump_until(&mut e, |e| state(e, a) == "completed" && state(e, b) == "completed");
    let finished: Vec<u64> = events
        .iter()
        .filter(|ev| ev["event"] == "operation" && ev["state"] == "completed")
        .filter_map(|ev| ev["id"].as_u64())
        .filter(|id| *id == a || *id == b)
        .collect();
    assert_eq!(finished, [b, a], "the reordered operation ran first");
}

#[test]
fn unknown_operation_ids_are_rejected() {
    let mut e = Engine::new(Context::desktop());
    for cmd in ["operation.status", "operation.pause", "operation.resume", "operation.cancel"] {
        assert_eq!(run(&mut e, cmd, json!({"id": 999}))["error"]["code"], "not_found", "{cmd}");
    }
}
