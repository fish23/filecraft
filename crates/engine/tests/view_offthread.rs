//! FC-ECO-01/02, AT-FC-PNL-05: a large listing is filtered and sorted by a worker, never on the
//! engine (= UI) thread. Until the new order is there the panel keeps the last finished one, and
//! commands that depend on what is visible (selection, filter) are exact all the same. The order
//! is taken over only in `Engine::pump`, so every check below is deterministic.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine, view_builds};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

const N: usize = 12_000;

fn ok(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    let v: Value = serde_json::from_str(&e.execute_json(&req)).unwrap();
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn tab(e: &mut Engine) -> Value {
    ok(e, "session.inspect", json!({}))["panels"][0]["tabs"][0].clone()
}

fn first(e: &mut Engine) -> String {
    ok(e, "nav.list", json!({"limit": 1}))["entries"][0]["name"].as_str().unwrap().to_owned()
}

fn total(e: &mut Engine) -> u64 {
    ok(e, "nav.list", json!({"limit": 1}))["total"].as_u64().unwrap()
}

/// Pumps until the listing is complete and its order built; returns the events.
fn settle(e: &mut Engine) -> Vec<Value> {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(e.pump());
        let t = tab(e);
        if t["loading"] == false && t["sorting"] != true {
            return events;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "does not settle: {t}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `N` files `f00000.txt`… (created out of order; every 1000th is a `.md`) in `d`.
fn large(t: &TempDir) -> Value {
    for i in 0..N {
        let n = (i * 7919) % N;
        t.file(format!("d/f{n:05}.{}", if n.is_multiple_of(1000) { "md" } else { "txt" }), b"");
    }
    json!({"location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}})
}

#[test]
fn a_large_directory_is_sorted_off_the_engine_thread() {
    let t = TempDir::new("offsort");
    let goto = large(&t);
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", goto);
    settle(&mut e);
    assert_eq!((first(&mut e).as_str(), total(&mut e)), ("f00000.md", N as u64));

    let before = view_builds();
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    assert_eq!(first(&mut e), "f00000.md", "the last finished order stays until the new one is there");
    assert_eq!(total(&mut e), N as u64, "and nothing disappears meanwhile");
    assert_eq!(tab(&mut e)["sorting"], true);
    let events = settle(&mut e);
    assert!(events.iter().any(|ev| ev["event"] == "view" && ev["panel"] == "left" && ev["tab"] == 0), "the frontend is told: {events:?}");
    assert_eq!(first(&mut e), format!("f{:05}.txt", N - 1));
    assert_eq!(tab(&mut e)["sorting"], false);
    assert_eq!(view_builds(), before, "this thread sorted nothing");
}

#[test]
fn entries_show_while_a_large_directory_loads_and_before_its_order_is_built() {
    let t = TempDir::new("offsort-load");
    let goto = large(&t);
    let mut e = Engine::new(Context::desktop());
    let before = view_builds();
    ok(&mut e, "nav.goto", goto);
    let start = Instant::now();
    loop {
        let done = e.pump().iter().any(|ev| ev["event"] == "listing" && ev["complete"] == true);
        if done {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(tab(&mut e)["sorting"], true);
    assert!(total(&mut e) > 0, "the panel is not empty while the order is built");
    settle(&mut e);
    assert_eq!(total(&mut e), N as u64);
    // At most a handful of small previews (one per first batches), never one per batch.
    assert!(view_builds() - before <= 6, "{} builds on this thread", view_builds() - before);
}

#[test]
fn only_the_last_of_several_quick_changes_is_shown() {
    let t = TempDir::new("offsort-last");
    let goto = large(&t);
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", goto);
    settle(&mut e);
    for p in [json!({"key": "size", "descending": true}), json!({"key": "modified"}), json!({"key": "extension"})] {
        ok(&mut e, "view.sort_set", p);
        assert_eq!(first(&mut e), "f00000.md", "still the first order");
    }
    let events = settle(&mut e);
    assert_eq!(events.iter().filter(|ev| ev["event"] == "view").count(), 1, "superseded orders are dropped: {events:?}");
    let page = ok(&mut e, "nav.list", json!({"limit": 13}));
    let names: Vec<&str> = page["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!((names[0], names[11], names[12]), ("f00000.md", "f11000.md", "f00001.txt"), "by extension, then name");
}

/// Back to an order that was dropped unseen: it has to be asked for again, not waited for.
#[test]
fn an_order_dropped_on_arrival_is_built_again_when_wanted_again() {
    let t = TempDir::new("offsort-again");
    let goto = large(&t);
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", goto);
    settle(&mut e);
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    assert_eq!(first(&mut e), "f00000.md"); // asked for
    std::thread::sleep(Duration::from_millis(500)); // finished, not taken over
    ok(&mut e, "view.sort_set", json!({"key": "name"}));
    e.pump(); // dropped
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    settle(&mut e);
    assert_eq!(first(&mut e), format!("f{:05}.txt", N - 1));
}

#[test]
fn selection_and_filter_are_exact_while_the_order_is_being_built() {
    let t = TempDir::new("offsort-select");
    let goto = large(&t);
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", goto);
    settle(&mut e);
    let before = view_builds();
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    ok(&mut e, "selection.all", json!({}));
    assert_eq!(tab(&mut e)["selection_count"], N);
    ok(&mut e, "view.filter_set", json!({"mask": "*.md"}));
    assert_eq!(tab(&mut e)["selection_count"], N / 1000, "what the filter hides leaves the selection at once");
    assert_eq!(ok(&mut e, "selection.mask", json!({"mask": "*", "select": true}))["matched"], N / 1000, "a mask sees the new filter");
    ok(&mut e, "selection.invert", json!({}));
    assert_eq!(tab(&mut e)["selection_count"], 0);
    settle(&mut e);
    assert_eq!((first(&mut e).as_str(), total(&mut e)), ("f11000.md", (N / 1000) as u64));
    assert_eq!(view_builds(), before, "this thread sorted nothing");
}

#[test]
fn another_directory_never_shows_the_entries_of_the_one_before() {
    let t = TempDir::new("offsort-leave");
    let goto = large(&t);
    t.file("small/only", b"");
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", goto);
    settle(&mut e);
    ok(&mut e, "view.sort_set", json!({"key": "size"}));
    assert_eq!(total(&mut e), N as u64);
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("small").to_str().unwrap()}}));
    settle(&mut e);
    std::thread::sleep(Duration::from_millis(200));
    e.pump();
    assert_eq!((first(&mut e).as_str(), total(&mut e)), ("only", 1));
    assert_eq!(tab(&mut e)["sorting"], false);
}

#[test]
fn small_directories_and_synchronous_runs_are_sorted_at_once() {
    let t = TempDir::new("offsort-sync");
    let goto = large(&t);
    t.file("small/a", b"");
    t.file("small/b", b"");
    let mut e = Engine::new(Context::desktop());
    ok(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("small").to_str().unwrap()}}));
    settle(&mut e);
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    assert_eq!(first(&mut e), "b");
    assert_eq!(tab(&mut e)["sorting"], false);

    // The CLI and MCP have no loop that would take a later result.
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", goto);
    ok(&mut e, "view.sort_set", json!({"key": "name", "descending": true}));
    assert_eq!(first(&mut e), format!("f{:05}.txt", N - 1));
    assert_eq!(tab(&mut e)["sorting"], false);
}
