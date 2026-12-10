//! AT-FC-PNL-05, AT-FC-ARC-03, AT-FC-ECO-01: asynchronous, progressive listing with stale
//! generation discard; event-driven wakeups; directory watching with refresh.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

/// Pumps engine events until `done` holds or the timeout passes; returns every event seen.
fn pump_until(e: &mut Engine, timeout: Duration, mut done: impl FnMut(&mut Engine, &[Value]) -> bool) -> Vec<Value> {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(e.pump());
        if done(e, &events) {
            return events;
        }
        assert!(start.elapsed() < timeout, "timed out; events so far: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn tab(e: &mut Engine) -> Value {
    run(e, "session.inspect", json!({}))["data"]["panels"][0]["tabs"][0].clone()
}

fn total(e: &mut Engine) -> u64 {
    run(e, "nav.list", json!({"limit": 1}))["data"]["total"].as_u64().unwrap_or(0)
}

#[test]
fn desktop_navigation_returns_immediately_and_completes_through_events() {
    let t = TempDir::new("async");
    t.file("a", b"");
    let wakes = Arc::new(AtomicUsize::new(0));
    let mut e = Engine::new(Context::desktop());
    let w = wakes.clone();
    e.set_waker(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let r = run(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    assert_eq!(r["status"], "ok");
    assert_eq!(r["data"]["pending"], true);
    let events = pump_until(&mut e, Duration::from_secs(5), |e, _| tab(e)["location"] == loc(t.path()) && !tab(e)["loading"].as_bool().unwrap());
    assert!(events.iter().any(|ev| ev["event"] == "listing" && ev["complete"] == true));
    assert!(wakes.load(Ordering::SeqCst) > 0, "the host is woken, not polling");
    assert_eq!(total(&mut e), 1);
}

#[test]
fn large_directories_arrive_in_batches() {
    let t = TempDir::new("batches");
    for i in 0..5000 {
        t.file(format!("f{i}"), b"");
    }
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    let events = pump_until(&mut e, Duration::from_secs(10), |e, _| !tab(e)["loading"].as_bool().unwrap() && total(e) == 5000);
    let batches = events.iter().filter(|ev| ev["event"] == "listing").count();
    assert!(batches >= 2, "expected progressive batches, got {batches}");
}

#[test]
fn rapid_navigation_keeps_only_the_latest_target() {
    let t = TempDir::new("rapid");
    for i in 0..3000 {
        t.file(format!("big/f{i}"), b"");
    }
    t.file("small/only", b"");
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("big"))}));
    run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("small"))}));
    pump_until(&mut e, Duration::from_secs(10), |e, _| !tab(e)["loading"].as_bool().unwrap());
    std::thread::sleep(Duration::from_millis(100));
    e.pump();
    assert_eq!(tab(&mut e)["location"], loc(&t.path().join("small")));
    assert_eq!(total(&mut e), 1, "entries of the superseded listing never leak in");
}

#[test]
fn failed_async_navigation_reports_a_notice_and_keeps_the_tab() {
    let t = TempDir::new("asyncfail");
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    pump_until(&mut e, Duration::from_secs(5), |e, _| !tab(e)["loading"].as_bool().unwrap());
    run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("missing"))}));
    let events = pump_until(&mut e, Duration::from_secs(5), |e, _| !tab(e)["loading"].as_bool().unwrap());
    assert!(events.iter().any(|ev| ev["event"] == "notice" && ev["code"] == "not_found"), "{events:?}");
    assert_eq!(tab(&mut e)["location"], loc(t.path()));
}

#[test]
fn watched_directory_refreshes_by_itself() {
    let t = TempDir::new("watch");
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    pump_until(&mut e, Duration::from_secs(5), |e, _| !tab(e)["loading"].as_bool().unwrap());
    assert_eq!(total(&mut e), 0);
    t.file("appeared", b"");
    pump_until(&mut e, Duration::from_secs(5), |e, _| total(e) == 1);
    std::fs::remove_file(t.path().join("appeared")).unwrap();
    pump_until(&mut e, Duration::from_secs(5), |e, _| total(e) == 0);
}

#[test]
fn deleted_current_directory_moves_the_tab_to_the_nearest_existing_parent() {
    let t = TempDir::new("gone");
    let deep = t.dir("a/b/c");
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": loc(&deep)}));
    pump_until(&mut e, Duration::from_secs(5), |e, _| !tab(e)["loading"].as_bool().unwrap());
    std::fs::remove_dir_all(t.path().join("a/b")).unwrap();
    let events = pump_until(&mut e, Duration::from_secs(5), |e, _| tab(e)["location"] == loc(&t.path().join("a")));
    assert!(events.iter().any(|ev| ev["event"] == "notice"), "the user is told why the tab moved");
}

#[test]
fn headless_cli_stays_synchronous() {
    let t = TempDir::new("sync");
    t.file("x", b"");
    let mut e = Engine::new(Context::headless_cli());
    let r = run(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    assert!(r["data"].get("pending").is_none());
    assert_eq!(total(&mut e), 1);
}

#[test]
fn watches_of_superseded_and_closed_listings_are_released() {
    let t = TempDir::new("watchrefs");
    t.file("one/a", b"");
    t.file("two/b", b"");
    let mut e = Engine::new(Context::desktop());
    if e.watch_usage().is_none() {
        eprintln!("NOT RUN: inotify unavailable");
        return;
    }
    for k in 0..30 {
        let dir = if k % 2 == 0 { "one" } else { "two" };
        run(&mut e, "nav.goto", json!({"location": loc(&t.path().join(dir))}));
    }
    let settled = |e: &mut Engine| {
        let s = run(e, "session.inspect", json!({}));
        s["data"]["panels"].as_array().unwrap().iter().all(|p| p["tabs"].as_array().unwrap().iter().all(|t| t["loading"] == false))
    };
    pump_until(&mut e, Duration::from_secs(10), |e, _| settled(e));
    std::thread::sleep(Duration::from_millis(100)); // late results of cancelled jobs
    pump_until(&mut e, Duration::from_secs(10), |e, _| settled(e));
    assert_eq!(e.watch_usage(), Some((1, 1)), "only the shown directory stays watched");
    run(&mut e, "tab.open", json!({"location": loc(&t.path().join("two"))}));
    pump_until(&mut e, Duration::from_secs(10), |e, _| settled(e));
    assert_eq!(e.watch_usage(), Some((1, 2)), "two tabs on one directory share the watch");
    run(&mut e, "tab.close", json!({"index": 1}));
    assert_eq!(e.watch_usage(), Some((1, 1)));
    run(&mut e, "nav.goto", json!({"location": loc(&t.path().join("one"))}));
    pump_until(&mut e, Duration::from_secs(10), |e, _| settled(e));
    assert_eq!(e.watch_usage(), Some((1, 1)), "navigating moves the watch");
}
