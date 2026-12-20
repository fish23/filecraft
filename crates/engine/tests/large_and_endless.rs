//! FC-FILE-01, FC-FILE-04, FC-VFS-02: files larger than memory, searches that must end, archives
//! whose scan takes long. One test at a time: the memory of the process is measured.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn inside(p: &Path, entry: &str) -> Value {
    json!({"kind": "archive", "container": loc(p), "entry": entry})
}

/// The most memory `f` needed above what the process had, in MiB.
fn peak_mib<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let field = |name: &str| -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap();
        s.lines().find_map(|l| l.strip_prefix(name)).unwrap().trim().trim_end_matches(" kB").trim().parse::<u64>().unwrap() / 1024
    };
    std::fs::write("/proc/self/clear_refs", "5").unwrap(); // resets VmHWM
    let before = field("VmRSS:");
    let r = f();
    (r, field("VmHWM:").saturating_sub(before))
}

fn octal(field: &mut [u8], v: u64) {
    let s = format!("{v:0width$o}", width = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
}

/// A TAR.GZ written without the code under test: `mib` MiB that do not compress, then `last.txt`.
fn big_tar_gz(path: &Path, mib: u64) {
    let header = |name: &str, size: u64| {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        octal(&mut h[100..108], 0o644);
        octal(&mut h[124..136], size);
        octal(&mut h[136..148], 1_700_000_000);
        h[156] = b'0';
        h[257..265].copy_from_slice(b"ustar\x0000");
        h[148..156].copy_from_slice(b"        ");
        let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h
    };
    let mut tar = std::process::Command::new("gzip")
        .arg("-1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::fs::File::create(path).unwrap())
        .spawn()
        .unwrap();
    let mut out = tar.stdin.take().unwrap();
    out.write_all(&header("big.bin", mib << 20)).unwrap();
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let block: Vec<u8> = (0..(1 << 20) / 8)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()
        })
        .collect();
    for i in 0..mib {
        // Never the same block within gzip's window.
        out.write_all(&block[(i as usize * 7) % 4096..]).unwrap();
        out.write_all(&block[..(i as usize * 7) % 4096]).unwrap();
    }
    out.write_all(&header("last.txt", 3)).unwrap();
    out.write_all(b"end").unwrap();
    out.write_all(&[0u8; 509 + 1024]).unwrap();
    drop(out);
    assert!(tar.wait().unwrap().success());
}

#[test]
fn a_file_larger_than_memory_is_read_by_ranges_at_once() {
    let _one = alone();
    let t = TempDir::new("huge");
    let path = t.path().join("huge.bin");
    let f = std::fs::File::create(&path).unwrap();
    let size: u64 = 4 << 40; // 4 TiB, sparse
    f.set_len(size).unwrap();
    std::os::unix::fs::FileExt::write_at(&f, b"near the end", size - 12).unwrap();
    let mut e = Engine::new(Context::headless_cli());
    let start = Instant::now();
    let (r, mib) = peak_mib(|| {
        let last = ok(&mut e, "file.read", json!({"location": loc(&path), "offset": size - 12, "length": 100}));
        let middle = ok(&mut e, "file.read", json!({"location": loc(&path), "offset": size / 2, "length": 1 << 20}));
        let past = ok(&mut e, "file.read", json!({"location": loc(&path), "offset": size + 5}));
        (last, middle, past)
    });
    assert_eq!((r.0["text"].as_str(), r.0["eof"].as_bool()), (Some("near the end"), Some(true)));
    assert_eq!((r.1["length"].as_u64(), r.1["eof"].as_bool()), (Some(1 << 20), Some(false)));
    assert_eq!((r.2["length"].as_u64(), r.2["eof"].as_bool()), (Some(0), Some(true)));
    assert!(start.elapsed() < Duration::from_secs(5), "it seeks, it does not read 4 TiB: {:?}", start.elapsed());
    assert!(mib < 64, "{mib} MiB for reading 1 MiB");
}

#[test]
fn a_huge_archive_needs_little_memory_and_no_disk() {
    let _one = alone();
    let t = TempDir::new("huge-tgz");
    let path = t.path().join("big.tar.gz");
    big_tar_gz(&path, 160);
    let spool = t.dir("spool");
    let mut e = Engine::new(Context::headless_cli().with_spool_dir(spool.clone()));
    let (_, mib) = peak_mib(|| {
        let l = ok(&mut e, "nav.goto", json!({"location": inside(&path, "/")}));
        assert!(l.is_object());
        assert_eq!(ok(&mut e, "nav.list", json!({}))["total"], 2);
        assert_eq!(ok(&mut e, "file.read", json!({"location": inside(&path, "/last.txt")}))["text"], "end");
        let r = ok(&mut e, "file.read", json!({"location": inside(&path, "/big.bin"), "offset": 100 << 20, "length": 1000}));
        assert_eq!(r["length"], 1000);
    });
    assert!(mib < 32, "{mib} MiB for a 160 MiB entry");
    assert_eq!(std::fs::read_dir(&spool).unwrap().count(), 0, "nothing unpacked to the disk");
}

#[test]
fn leaving_an_archive_stops_its_scan() {
    let _one = alone();
    let t = TempDir::new("scan-stop");
    t.file("small/a.txt", b"");
    let mut whole = Duration::ZERO;
    for i in 0..4 {
        let p = t.path().join(format!("{i}.tar.gz"));
        if i == 0 {
            big_tar_gz(&p, 200);
            let start = Instant::now();
            ok(&mut Engine::new(Context::headless_cli()), "file.stat", json!({"location": inside(&p, "/last.txt")}));
            whole = start.elapsed();
        } else {
            std::fs::copy(t.path().join("0.tar.gz"), p).unwrap();
        }
    }
    // Both workers are busy with archives the user has already left: the next directory must not
    // wait for the end of the scans.
    let mut e = Engine::new(Context::desktop());
    for i in 0..4 {
        ok(&mut e, "nav.goto", json!({"location": inside(&t.path().join(format!("{i}.tar.gz")), "/")}));
        std::thread::sleep(Duration::from_millis(30));
    }
    let start = Instant::now();
    ok(&mut e, "nav.goto", json!({"location": loc(&t.path().join("small"))}));
    loop {
        e.pump();
        if ok(&mut e, "session.inspect", json!({}))["panels"][0]["tabs"][0]["location"] == loc(&t.path().join("small")) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(start.elapsed() < whole / 2 + Duration::from_millis(100), "{:?}, a whole scan takes {whole:?}", start.elapsed());
}

#[test]
fn symlink_cycles_do_not_make_find_endless() {
    let _one = alone();
    let t = TempDir::new("find-cycle");
    t.file("r/a/x.txt", b"");
    for (to, at) in [("..", "r/a/up"), (".", "r/self"), ("../..", "r/a/root"), ("loop2", "r/loop1"), ("loop1", "r/loop2")] {
        std::os::unix::fs::symlink(to, t.path().join(at)).unwrap();
    }
    let mut e = Engine::new(Context::headless_cli());
    let r = ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "mask": "*.txt;loop?"}));
    let mut found: Vec<_> =
        r["results"].as_array().unwrap().iter().map(|r| r["location"]["path"].as_str().unwrap().rsplit('/').next().unwrap()).collect();
    found.sort_unstable();
    assert_eq!(found, ["loop1", "loop2", "x.txt"], "each once");
    assert_eq!(r["truncated"], false);
}

#[test]
fn find_keeps_its_time_limit_and_can_be_cancelled_even_inside_an_archive() {
    let _one = alone();
    let t = TempDir::new("find-time");
    t.file("r/first.txt", b"");
    t.dir("r/sub");
    for i in 0..3 {
        let p = t.path().join(format!("r/sub/{i}.tar.gz"));
        if i == 0 { big_tar_gz(&p, 400) } else { std::fs::copy(t.path().join("r/sub/0.tar.gz"), p).map(|_| ()).unwrap() }
    }
    let all = json!({"root": loc(&t.path().join("r")), "mask": "*.txt", "include_archives": true, "max_seconds": 60});
    let mut e = Engine::new(Context::headless_cli());
    let start = Instant::now();
    let mut p = all.clone();
    p["max_seconds"] = json!(0);
    let r = ok(&mut e, "file.find", p);
    assert_eq!(r["truncated"], true, "{r}");
    assert!(start.elapsed() < Duration::from_secs(1));
    // Cancelled from another thread in the middle of a scan.
    let cancel = e.canceller();
    let when = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancel.store(true, Ordering::SeqCst);
        Instant::now()
    });
    let v = run(&mut e, "file.find", all);
    let ended = Instant::now();
    assert_eq!(v["error"]["code"], "cancelled", "{v}");
    assert!(ended.duration_since(when.join().unwrap()) < Duration::from_millis(500), "it stops at once");
    e.canceller().store(false, Ordering::SeqCst);
    assert_eq!(ok(&mut e, "file.find", json!({"root": loc(&t.path().join("r")), "mask": "*.txt"}))["results"].as_array().unwrap().len(), 1);
}
