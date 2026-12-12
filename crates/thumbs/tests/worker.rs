//! FC-VIEW-04: one worker, visible entries first, cancellation, a cache within its budget.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use filecraft_thumbs::{Request, State, Thumbnailer};

fn ppm(side: u32) -> Vec<u8> {
    let mut v = format!("P6 {side} {side} 255\n").into_bytes();
    v.extend(std::iter::repeat_n(128u8, (side * side * 3) as usize));
    v
}

fn request(key: &str, log: &Arc<Mutex<Vec<String>>>, bytes: Vec<u8>) -> Request {
    let (log, key_) = (log.clone(), key.to_owned());
    Request {
        key: key.to_owned(),
        max: 64,
        load: Box::new(move || {
            log.lock().unwrap().push(key_);
            Ok(bytes)
        }),
    }
}

/// A request that blocks its loader until the test lets it go.
fn gate(key: &str, log: &Arc<Mutex<Vec<String>>>) -> (Request, Receiver<()>, Sender<()>) {
    let (started_tx, started) = channel();
    let (release, released) = channel::<()>();
    let (log, key_) = (log.clone(), key.to_owned());
    let r = Request {
        key: key.to_owned(),
        max: 64,
        load: Box::new(move || {
            log.lock().unwrap().push(key_);
            let _ = started_tx.send(());
            let _ = released.recv_timeout(Duration::from_secs(10));
            Ok(ppm(8))
        }),
    };
    (r, started, release)
}

fn idle(t: &Thumbnailer) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while t.busy() {
        assert!(Instant::now() < deadline, "the worker did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn thumbnailer(budget: usize) -> (Thumbnailer, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    (
        Thumbnailer::new(
            budget,
            Arc::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
        ),
        wakes,
    )
}

#[test]
fn what_is_wanted_is_decoded_in_order_and_the_ui_is_woken() {
    let (t, wakes) = thumbnailer(1 << 20);
    let log = Arc::new(Mutex::new(Vec::new()));
    t.want(["a", "b", "c"].map(|k| request(k, &log, ppm(128))).into());
    idle(&t);
    assert_eq!(*log.lock().unwrap(), ["a", "b", "c"]);
    assert!(t.poll());
    assert!(!t.poll(), "nothing new since");
    assert!(wakes.load(Ordering::SeqCst) >= 1);
    match t.state("a") {
        Some(State::Ready(thumb)) => assert_eq!((thumb.width, thumb.height), (64, 64)),
        other => panic!("{other:?}"),
    }
    assert_eq!(t.cached_bytes(), 3 * 64 * 64 * 4);
    // Cached: not loaded again.
    t.want(["a", "c"].map(|k| request(k, &log, ppm(8))).into());
    idle(&t);
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[test]
fn a_new_wish_drops_what_is_not_visible_any_more() {
    let (t, _) = thumbnailer(1 << 20);
    let log = Arc::new(Mutex::new(Vec::new()));
    let (first, started, release) = gate("first", &log);
    let mut wish = vec![first];
    wish.extend(["old1", "old2"].map(|k| request(k, &log, ppm(8))));
    t.want(wish);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(t.state("old1"), Some(State::Pending));
    // The user scrolled away while "first" was being read.
    t.want(vec![request("new", &log, ppm(8))]);
    assert_eq!(t.state("old1"), None, "cancelled");
    release.send(()).unwrap();
    idle(&t);
    assert_eq!(*log.lock().unwrap(), ["first", "new"]);
}

#[test]
fn the_cache_keeps_within_its_budget_and_never_thrashes() {
    // Room for two 64×64 thumbnails.
    let (t, _) = thumbnailer(2 * 64 * 64 * 4);
    let log = Arc::new(Mutex::new(Vec::new()));
    for k in ["a", "b", "c"] {
        t.want(vec![request(k, &log, ppm(64))]);
        idle(&t);
    }
    assert!(t.cached_bytes() <= 2 * 64 * 64 * 4);
    assert_eq!(t.state("a"), None, "the least recently wanted went first");
    assert!(matches!(t.state("c"), Some(State::Ready(_))));
    // More visible than fits: what fits is kept, the rest waits, nothing is decoded again and again.
    log.lock().unwrap().clear();
    for _ in 0..5 {
        t.want(["d", "e", "f", "g"].map(|k| request(k, &log, ppm(64))).into());
        idle(&t);
    }
    assert!(log.lock().unwrap().len() <= 3, "{:?}", log.lock().unwrap());
    assert!(t.cached_bytes() <= 2 * 64 * 64 * 4);
}

#[test]
fn failures_are_remembered_and_a_panicking_load_does_not_kill_the_worker() {
    let (t, _) = thumbnailer(1 << 20);
    let log = Arc::new(Mutex::new(Vec::new()));
    let tries = Arc::new(AtomicUsize::new(0));
    let failing = |key: &str| {
        let tries = tries.clone();
        Request {
            key: key.to_owned(),
            max: 64,
            load: Box::new(move || {
                tries.fetch_add(1, Ordering::SeqCst);
                Err("unreadable".into())
            }),
        }
    };
    let panicking = Request { key: "boom".into(), max: 64, load: Box::new(|| panic!("loader")) };
    t.want(vec![failing("x"), panicking, request("junk", &log, b"not a picture".to_vec()), request("ok", &log, ppm(8))]);
    idle(&t);
    for k in ["x", "boom", "junk"] {
        assert_eq!(t.state(k), Some(State::Failed), "{k}");
    }
    assert!(matches!(t.state("ok"), Some(State::Ready(_))));
    t.want(vec![failing("x")]);
    idle(&t);
    assert_eq!(tries.load(Ordering::SeqCst), 1, "not tried again");
}
