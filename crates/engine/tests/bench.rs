//! FC-ECO measurements of the engine (SPEC §12, AT-FC-ECO-01/02). Not part of the test run:
//! `scripts/bench.sh` starts each one in its own release process, so the memory figures are its
//! own. They print `BENCH` lines and assert only that the work was done; the targets of SPEC §12
//! are a proposal and are compared in the report.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "b", "command": command, "params": params}).to_string();
    let v: Value = serde_json::from_str(&e.execute_json(&req)).unwrap();
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

/// Entries the tab shows now; 0 while it has no location yet.
fn listed(e: &mut Engine) -> u64 {
    let v: Value = serde_json::from_str(&e.execute_json(r#"{"schema":1,"request_id":"b","command":"nav.list","params":{"limit":1}}"#)).unwrap();
    v["data"]["total"].as_u64().unwrap_or(0)
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

/// A `/proc/self/status` value in MiB.
fn memory(key: &str) -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = s.lines().find(|l| l.starts_with(key)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Pumps until the order shown is the one asked for; returns the longest single step in ms, i.e.
/// what the UI thread was held up.
fn settle_order(e: &mut Engine) -> f64 {
    let mut longest: f64 = 0.0;
    loop {
        let t = Instant::now();
        e.pump();
        run(e, "nav.list", json!({"limit": 50}));
        longest = longest.max(ms(t.elapsed()));
        if !e.session().panels[0].tabs[0].sorting() {
            return longest;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A directory with `n` empty files, kept between runs when `FC_BENCH_DIR` is set.
fn fixture(n: usize, temp: &TempDir) -> PathBuf {
    let dir = std::env::var_os("FC_BENCH_DIR").map_or_else(|| temp.path().to_path_buf(), PathBuf::from).join(format!("list-{n}"));
    if !dir.join(".complete").exists() {
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..n {
            std::fs::File::create(dir.join(format!("file-{:07}.txt", (i * 7919) % n))).unwrap();
        }
        std::fs::File::create(dir.join(".complete")).unwrap();
    }
    dir
}

#[test]
#[ignore = "benchmark"]
fn bench_listing() {
    let n: usize = std::env::var("FC_BENCH_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let temp = TempDir::new("bench-list");
    let dir = fixture(n, &temp);
    let (mut first, mut full, mut load_blocked) = (Vec::new(), Vec::new(), Vec::new());
    let base = memory("VmRSS:");
    let mut engine = None;
    // One warm-up run, then five measured ones (warm cache).
    for round in 0..6 {
        drop(engine.take());
        let mut e = Engine::new(Context::desktop());
        // D-41 shows hidden entries; the fixture's `.complete` mark is not one of the `n`.
        run(&mut e, "view.hidden_set", json!({"show": false}));
        let start = Instant::now();
        run(&mut e, "nav.goto", json!({"location": loc(&dir)}));
        let mut shown = None;
        loop {
            let step = Instant::now();
            let done = e.pump().iter().any(|ev| ev["event"] == "listing" && ev["complete"] == true);
            if shown.is_none() && listed(&mut e) > 0 {
                shown = Some(start.elapsed());
            }
            load_blocked.push(ms(step.elapsed()));
            if done {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(600), "listing does not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Complete for the user: every entry, in order.
        load_blocked.push(settle_order(&mut e));
        if round > 0 {
            first.push(ms(shown.unwrap_or_else(|| start.elapsed())));
            full.push(ms(start.elapsed()));
        }
        engine = Some(e);
    }
    let mut e = engine.unwrap();
    assert_eq!(run(&mut e, "nav.list", json!({"limit": 1}))["total"], n as u64);
    let loaded = memory("VmRSS:");
    let peak = memory("VmHWM:");
    let (mut sorts, mut blocked) = (Vec::new(), Vec::new());
    for key in ["size", "name", "modified", "extension", "name"] {
        let t = Instant::now();
        run(&mut e, "view.sort_set", json!({"key": key}));
        // The first reader asks for the order; a large one comes from the worker.
        run(&mut e, "nav.list", json!({"limit": 50}));
        blocked.push(ms(t.elapsed()));
        blocked.push(settle_order(&mut e));
        sorts.push(ms(t.elapsed()));
    }
    let mut moves = Vec::new();
    for i in 0..200 {
        let t = Instant::now();
        run(&mut e, "cursor.move", json!({"by": if i % 3 == 0 { -1 } else { 2 }}));
        run(&mut e, "nav.list", json!({"offset": i, "limit": 50}));
        moves.push(ms(t.elapsed()));
    }
    println!(
        "BENCH listing n={n} first_rows_p95_ms={:.1} complete_p95_ms={:.1} load_ui_blocked_max_ms={:.1}",
        percentile(&mut first, 0.95),
        percentile(&mut full, 0.95),
        percentile(&mut load_blocked, 1.0)
    );
    println!(
        "BENCH listing n={n} sort_max_ms={:.1} sort_ui_blocked_max_ms={:.2} cursor_and_page_p95_ms={:.2}",
        percentile(&mut sorts, 1.0),
        percentile(&mut blocked, 1.0),
        percentile(&mut moves, 0.95)
    );
    println!("BENCH listing n={n} rss_before_mib={base:.0} rss_loaded_mib={loaded:.0} rss_peak_mib={peak:.0}");
}

#[test]
#[ignore = "benchmark"]
fn bench_cancellation() {
    let t = TempDir::new("bench-cancel");
    let src = t.path().join("big.bin");
    std::fs::File::create(&src).unwrap().set_len(1 << 30).unwrap();
    let mut e = Engine::new(Context::desktop());
    let mut samples = Vec::new();
    for i in 0..20 {
        let dest = t.dir(format!("d{i}"));
        let id = run(&mut e, "file.copy", json!({"sources": [loc(&src)], "dest": loc(&dest)}))["operation_id"].as_u64().unwrap();
        // Cancel while the data is moving.
        let start = Instant::now();
        while run(&mut e, "operation.status", json!({"id": id}))["state"] != "running" {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(40));
        let asked = Instant::now();
        run(&mut e, "operation.cancel", json!({"id": id}));
        loop {
            e.pump();
            let state = run(&mut e, "operation.status", json!({"id": id}))["state"].as_str().unwrap().to_owned();
            if state != "running" && state != "cancelling" {
                assert_ne!(state, "completed", "the file was copied before the cancel");
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        samples.push(ms(asked.elapsed()));
        std::fs::remove_dir_all(&dest).unwrap();
    }
    println!("BENCH cancel copy n={} p50_ms={:.1} p95_ms={:.1}", samples.len(), percentile(&mut samples, 0.5), percentile(&mut samples, 0.95));
}

/// A file much larger than the copy buffers goes through the engine as a stream.
#[test]
#[ignore = "benchmark"]
fn bench_large_copy_memory() {
    let t = TempDir::new("bench-big");
    let size: u64 = 2 << 30;
    let src = t.path().join("sparse.bin");
    std::fs::File::create(&src).unwrap().set_len(size).unwrap();
    let dest = t.dir("dest");
    let mut e = Engine::new(Context::headless_cli());
    let before = memory("VmHWM:");
    let start = Instant::now();
    run(&mut e, "file.copy", json!({"sources": [loc(&src)], "dest": loc(&dest)}));
    let took = start.elapsed();
    assert_eq!(std::fs::metadata(dest.join("sparse.bin")).unwrap().len(), size);
    println!(
        "BENCH copy 2 GiB sparse source: {:.0} MiB/s, peak_rss_growth_mib={:.0}",
        size as f64 / 1048576.0 / took.as_secs_f64(),
        memory("VmHWM:") - before
    );
}

/// AP.E: a policy with ten thousand grants.
#[test]
#[ignore = "benchmark"]
fn bench_large_grant_list() {
    let t = TempDir::new("bench-grants");
    let root = t.dir("root");
    let mut args: Vec<std::ffi::OsString> = vec!["--root".into(), root.clone().into(), "--read-root".into()];
    for i in 0..10_000 {
        std::fs::create_dir(root.join(format!("g{i:05}"))).unwrap();
        args.push(format!("g{i:05}").into());
    }
    let start = Instant::now();
    let (access, rest) = AccessArgs::extract(args).unwrap();
    assert!(rest.is_empty());
    let policy = AccessPolicy::resolve(&access, &root, LaunchKind::Local).unwrap().unwrap();
    let resolve = start.elapsed();
    let mut e = Engine::new(Context::headless_cli().with_access(Arc::new(policy)));
    let (mut enter, mut top) = (Vec::new(), Vec::new());
    for i in 0..50 {
        let s = Instant::now();
        run(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": format!("/g{:05}", i * 197 % 10_000)}}));
        enter.push(ms(s.elapsed()));
        let s = Instant::now();
        run(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": "/"}}));
        top.push(ms(s.elapsed()));
    }
    let listed = run(&mut e, "nav.list", json!({"limit": 1}))["total"].as_u64().unwrap();
    assert_eq!(listed, 10_000);
    println!(
        "BENCH grants n=10000 resolve_ms={:.0} enter_grant_p95_ms={:.2} list_root_p95_ms={:.1} rss_mib={:.0}",
        ms(resolve),
        percentile(&mut enter, 0.95),
        percentile(&mut top, 0.95),
        memory("VmRSS:")
    );
}
