//! FC-ECO measurements of the sandbox (SPEC §5a.9). Run by `scripts/bench.sh`, not by the test
//! run. `FC_BENCH_N` is the number of changes (one journal record with `fsync` each).
#![cfg(target_os = "linux")]

mod common;

use std::time::{Duration, Instant};

use common::{raw, v};
use filecraft_sandbox::{CreateOptions, DiskReserve, Filter, Mode, Store, WriteOptions};
use filecraft_testkit::TempDir;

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

#[test]
#[ignore = "benchmark"]
fn bench_sandbox() {
    let n: usize = std::env::var("FC_BENCH_N").ok().and_then(|x| x.parse().ok()).unwrap_or(10_000);
    let t = TempDir::new("bench-sandbox");
    let base = t.dir("base");
    for i in 0..n {
        std::fs::File::create(base.join(format!("f{i:07}"))).unwrap();
    }
    let store = Store::open(&t.path().join("store")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let mut sb = store.create(&raw(&base), &CreateOptions::default()).unwrap();
    // Writes with the journal (fsync), measured while the index grows to `n` entries.
    let mut writes = Vec::new();
    let started = Instant::now();
    for i in 0..n {
        let s = Instant::now();
        sb.remove(&v(&format!("f{i:07}"))).unwrap();
        writes.push(ms(s.elapsed()));
    }
    let building = started.elapsed();
    let last = writes[writes.len() - writes.len() / 10..].to_vec();
    let mut last = last;
    println!(
        "BENCH sandbox n={n} build_s={:.1} change_p50_ms={:.2} change_p95_ms={:.2} change_p95_last_tenth_ms={:.2} used_kib={}",
        building.as_secs_f64(),
        percentile(&mut writes, 0.5),
        percentile(&mut writes, 0.95),
        percentile(&mut last, 0.95),
        sb.quota().used() / 1024
    );
    let id = sb.id();
    sb.close().unwrap();
    let before = memory("VmRSS:");
    let s = Instant::now();
    let sb = store.open_sandbox(id, Mode::Read).unwrap();
    let open = s.elapsed();
    println!("BENCH sandbox n={n} open_ms={:.0} rss_growth_mib={:.0}", ms(open), memory("VmRSS:") - before);
    let s = Instant::now();
    let page = sb.diff(Filter::Changes, 0, 100).unwrap();
    println!("BENCH sandbox n={n} diff_first_page_ms={:.0}", ms(s.elapsed()));
    assert_eq!(page.items.len(), 100.min(n));
    let s = Instant::now();
    let all = sb.diff(Filter::All, 0, 100).unwrap();
    println!("BENCH sandbox n={n} diff_all_first_page_ms={:.0}", ms(s.elapsed()));
    drop(all);
    drop(sb);
    let s = Instant::now();
    let review = store.review(id).unwrap();
    println!("BENCH sandbox n={n} review_open_ms={:.0}", ms(s.elapsed()));
    drop(review);
}

#[test]
#[ignore = "benchmark"]
fn bench_sandbox_stream() {
    let t = TempDir::new("bench-sandbox-stream");
    let base = t.dir("base");
    let size: u64 = 1 << 30;
    std::fs::File::create(base.join("big.bin")).unwrap().set_len(size).unwrap();
    let store = Store::open(&t.path().join("store")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let mut sb = store.create(&raw(&base), &CreateOptions { quota: 3 << 30, ..CreateOptions::default() }).unwrap();
    let before = memory("VmHWM:");
    let mut source = sb.open_read(&v("big.bin")).unwrap();
    let s = Instant::now();
    sb.write_file(&v("copy.bin"), &mut source, &WriteOptions::default()).unwrap();
    println!(
        "BENCH sandbox copy 1 GiB inside the overlay: {:.0} MiB/s, peak_rss_growth_mib={:.0}",
        size as f64 / 1048576.0 / s.elapsed().as_secs_f64(),
        memory("VmHWM:") - before
    );
    assert!(sb.stat(&v("copy.bin")).is_ok());
}
