//! FC-PNL-05: more changes than the kernel queues (16384 by default). The panel still ends up
//! with what is really on the disk. One test: it blocks the watcher thread on purpose.
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_model::RawPath;
use filecraft_platform::{WatchEvent, Watcher};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn flood(t: &TempDir) {
    let queue: usize = std::fs::read_to_string("/proc/sys/fs/inotify/max_queued_events").unwrap().trim().parse().unwrap();
    for i in 0..queue / 2 + 1000 {
        let p = t.path().join(format!("d/tmp{}", i % 2));
        std::fs::write(&p, b"").unwrap(); // created, closed after writing
        std::fs::remove_file(&p).unwrap(); // deleted
    }
}

#[test]
fn a_lost_event_queue_refreshes_everything() {
    // The watcher says that events were lost.
    let t = TempDir::new("overflow");
    t.file("d/first", b"");
    let (tx, rx) = mpsc::channel();
    let (go_tx, go) = mpsc::channel::<()>();
    let go = std::sync::Mutex::new(go);
    let held = AtomicBool::new(false);
    let w = Watcher::new(move |ev| {
        let _ = tx.send(ev);
        if !held.swap(true, Ordering::SeqCst) {
            let _ = go.lock().unwrap().recv();
        }
    })
    .unwrap();
    w.watch(&RawPath::from_bytes(t.path().join("d").to_str().unwrap().as_bytes().to_vec())).unwrap();
    t.file("d/second", b"");
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(WatchEvent::Changed(_))));
    flood(&t);
    go_tx.send(()).unwrap();
    let start = Instant::now();
    while rx.recv_timeout(Duration::from_secs(5)).expect("an overflow is reported") != WatchEvent::Overflow {
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    drop(w);

    // The panel: its watcher is held up while the directory changes too fast.
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let waits = Arc::new(AtomicUsize::new(0));
    let mut e = Engine::new(Context::desktop());
    run(&mut e, "nav.goto", json!({"location": {"kind": "local", "path": t.path().join("d").to_str().unwrap()}}));
    let listed = |e: &mut Engine| -> Vec<String> {
        e.pump();
        let v = run(e, "nav.list", json!({"limit": 1000}));
        let mut n: Vec<_> = v["data"]["entries"].as_array().into_iter().flatten().map(|x| x["name"].as_str().unwrap().to_owned()).collect();
        n.sort();
        n
    };
    let wait = |e: &mut Engine, names: &[&str]| {
        let start = Instant::now();
        while listed(e) != names {
            assert!(start.elapsed() < Duration::from_secs(20), "{:?} instead of {names:?}", listed(e));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut e, &["first", "second"]);
    let (g, n) = (gate.clone(), waits.clone());
    e.set_waker(Arc::new(move || {
        if std::thread::current().name() == Some("filecraft-watch") {
            n.fetch_add(1, Ordering::SeqCst);
            let mut open = g.0.lock().unwrap();
            while !*open {
                open = g.1.wait(open).unwrap();
            }
        }
    }));
    t.file("d/third", b"");
    let start = Instant::now();
    while waits.load(Ordering::SeqCst) == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "the watcher never woke the host");
        std::thread::sleep(Duration::from_millis(1));
    }
    wait(&mut e, &["first", "second", "third"]);
    flood(&t);
    // This change comes after the queue is full: nobody is told about it by name.
    t.file("d/unseen", b"");
    std::fs::remove_file(t.path().join("d/first")).unwrap();
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    wait(&mut e, &["second", "third", "unseen"]);
}
