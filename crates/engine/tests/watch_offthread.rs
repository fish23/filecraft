//! FC.04 rest (FC-PNL-05, FC-ARC-03): `inotify_add_watch` resolves the path and can hang on a
//! stuck file system, so the engine thread must never call it. A test-only delay in the watcher
//! stands in for the hung mount. One test per binary: the delay is process-wide.

use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

const DELAY: u64 = 1500;

#[test]
fn a_hanging_watch_never_blocks_the_engine_thread_and_the_watch_still_works() {
    let t = TempDir::new("watchslow");
    t.file("d/a", b"");
    filecraft_platform::set_watch_delay_for_tests(DELAY);
    let mut e = Engine::new(Context::desktop());
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    let mut timed = |e: &mut Engine, f: &mut dyn FnMut(&mut Engine) -> Value| {
        let s = Instant::now();
        let v = f(e);
        slowest = slowest.max(s.elapsed());
        v
    };
    let r = timed(&mut e, &mut |e| run(e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}})));
    assert_eq!(r["status"], "ok", "{r}");
    let mut complete = false;
    while !complete {
        let events = timed(&mut e, &mut |e| Value::Array(e.pump()));
        complete = events.as_array().unwrap().iter().any(|ev| ev["event"] == "listing" && ev["complete"] == true);
        assert!(start.elapsed() < Duration::from_secs(20), "listing never completed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(slowest < Duration::from_millis(300), "the engine thread blocked for {slowest:?} (watch delay {DELAY} ms)");
    // The watch was added (in a worker) and reports changes.
    filecraft_platform::set_watch_delay_for_tests(0);
    t.file("d/b", b"");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = Instant::now();
        e.pump();
        assert!(s.elapsed() < Duration::from_millis(300));
        let n = run(&mut e, "nav.list", json!({}))["data"]["total"].as_u64().unwrap_or(0);
        if n == 2 {
            break;
        }
        assert!(Instant::now() < deadline, "the change was not seen: the watch is missing");
        std::thread::sleep(Duration::from_millis(5));
    }
}
