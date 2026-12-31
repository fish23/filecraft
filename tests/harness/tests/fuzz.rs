//! FC-QA-04: damaged input from outside (command envelopes, MCP messages, archives, time zone
//! files). Every case starts from `corpus/` and is changed by a seeded generator, so a run is
//! repeatable and bounded. More rounds: `FC_FUZZ_ROUNDS=200000`; one case again:
//! `FC_FUZZ_SEED=<the number of the failure>`. The whole corpus always runs unchanged too.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_model::{EntryKind, Location, RawPath};
use filecraft_testkit::TempDir;
use filecraft_vfs::{ArchiveLimits, Vfs};
use serde_json::Value;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Values at which lengths, counts and offsets break.
const EDGES: &[u64] = &[0, 1, 0x7f, 0x80, 0xff, 0x7fff, 0xffff, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, u64::MAX, i64::MAX as u64];

fn mutate(corpus: &[(String, Vec<u8>)], words: &[&[u8]], seed: u64) -> (String, Vec<u8>) {
    let mut r = Rng::new(seed);
    let (name, data) = &corpus[r.below(corpus.len())];
    let mut b = data.clone();
    for _ in 0..1 + r.below(6) {
        let at = r.below(b.len() + 1);
        let len = r.below(16).min(b.len() - at);
        match r.below(9) {
            0 if at < b.len() => b[at] ^= 1 << r.below(8),
            1 if at < b.len() => b[at] = r.next() as u8,
            2 => b.truncate(at),
            3 => drop(b.drain(at..at + len)),
            4 => {
                let piece = b[at..at + len].to_vec();
                let to = r.below(b.len() + 1);
                b.splice(to..to, piece);
            }
            // A number at its edge, in both byte orders and three widths.
            5 => {
                let v = EDGES[r.below(EDGES.len())];
                let w = [2, 4, 8][r.below(3)];
                let bytes = if r.below(2) == 0 { v.to_le_bytes()[..w].to_vec() } else { v.to_be_bytes()[8 - w..].to_vec() };
                for (i, x) in bytes.into_iter().enumerate() {
                    if let Some(d) = b.get_mut(at + i) {
                        *d = x;
                    }
                }
            }
            6 if !words.is_empty() => {
                let w = words[r.below(words.len())];
                b.splice(at..at + len, w.iter().copied());
            }
            7 => {
                let other = &corpus[r.below(corpus.len())].1;
                let from = r.below(other.len() + 1);
                b.truncate(at);
                b.extend_from_slice(&other[from..]);
            }
            _ => b.resize(b.len() + r.below(64), r.next() as u8),
        }
        b.truncate(1 << 20);
    }
    (name.clone(), b)
}

fn corpus(dir: &str) -> Vec<(String, Vec<u8>)> {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus").join(dir);
    let mut files: Vec<PathBuf> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    assert!(files.len() >= 4, "{dir}: the corpus is there");
    files.into_iter().map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(p).unwrap())).collect()
}

/// Runs the corpus and then the changed inputs through `check`, which panics on a finding.
fn fuzz(dir: &str, rounds: u64, words: &[&[u8]], mut check: impl FnMut(&str, &[u8])) {
    let corpus = corpus(dir);
    for (name, data) in &corpus {
        check(name, data);
    }
    let seeds: Vec<u64> = match std::env::var("FC_FUZZ_SEED") {
        Ok(s) => vec![s.parse().unwrap()],
        Err(_) => (1..=std::env::var("FC_FUZZ_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(rounds)).collect(),
    };
    for seed in seeds {
        let (name, data) = mutate(&corpus, words, seed);
        let start = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| check(&name, &data)));
        let slow = start.elapsed() > Duration::from_secs(5);
        if r.is_err() || slow {
            let kept = std::env::temp_dir().join(format!("filecraft-fuzz-{dir}-{seed}-{name}"));
            let _ = std::fs::write(&kept, &data);
            panic!("{dir}: seed {seed} ({name}) {}; the input is in {}", if slow { "took too long" } else { "failed" }, kept.display());
        }
    }
}

/// A session that may only read a small directory: nothing a changed request says can do harm.
fn reader(t: &TempDir) -> Engine {
    t.file("root/in/a.txt", b"hello");
    for (name, data) in corpus("archive") {
        t.file(format!("root/in/{name}"), &data);
    }
    let root = t.path().join("root");
    let args: Vec<std::ffi::OsString> = vec!["--root".into(), root.clone().into(), "--read-root".into(), "./in".into()];
    let (args, _) = AccessArgs::extract(args).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Automation).unwrap().unwrap();
    Engine::new(Context::automation(std::sync::Arc::new(policy)).unwrap())
}

const JSON: &[&[u8]] = &[
    b"null",
    b"true",
    b"-1",
    b"1e999",
    b"18446744073709551616",
    b"[[[[[[[[",
    b"{\"a\":",
    b"\"\\ud800\"",
    b"\"\\u0000\"",
    b"\"..\"",
    b"\"/\"",
    b"{}",
    b"[]",
    b"\xff\xfe",
    b"\"kind\"",
    b"\"archive\"",
    b"\"sandbox\"",
    b"\"git\"",
    b"nav.enter",
    b"file.find",
    b"tree.children",
    b"tab.open",
];

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn command_envelopes() {
    let t = TempDir::new("fuzz-json");
    let mut e = reader(&t);
    let host = t.path().to_string_lossy().into_owned();
    fuzz("envelope", 6000, JSON, |_, data| {
        let Ok(text) = std::str::from_utf8(data) else { return };
        let out = e.execute_json(text);
        let v: Value = serde_json::from_str(&out).expect("the answer is JSON");
        assert!(v["status"] == "ok" || v["error"]["code"].is_string(), "{out}");
        assert!(!out.contains(&host), "a host path got out: {out}");
        let _ = e.pump();
    });
    assert_eq!(std::fs::read(t.path().join("root/in/a.txt")).unwrap(), b"hello");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn mcp_messages() {
    let t = TempDir::new("fuzz-mcp");
    let mut s = filecraft_mcp_adapter::Server::new(reader(&t));
    fuzz("envelope", 6000, JSON, |_, data| {
        if let Some(v) = s.handle(data) {
            assert!(v["jsonrpc"] == "2.0" && (v.get("result").is_some() != v.get("error").is_some()), "{v}");
        }
    });
}

#[test]
fn archives() {
    let t = TempDir::new("fuzz-archive");
    let limits = ArchiveLimits {
        max_entries: 10_000,
        max_metadata_bytes: 1 << 20,
        max_entry_bytes: 4 << 20,
        max_total_bytes: 8 << 20,
        max_temp_bytes: 4 << 20,
        ..ArchiveLimits::default()
    };
    let spool = t.dir("spool");
    let words: &[&[u8]] =
        &[b"PK\x03\x04", b"PK\x01\x02", b"PK\x05\x06", b"PK\x06\x06", b"ustar\0", b"../../x", b"/abs", b"\x1f\x8b\x08", b"9999999 path=x\n"];
    fuzz("archive", 3000, words, |name, data| {
        // A new file every time: the index of an archive is kept by its identity.
        let path = t.path().join(name);
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, data).unwrap();
        let vfs = Vfs::unrestricted().with_archive_limits(limits).with_spool_dir(spool.clone());
        let container = Location::Local(filecraft_platform::path_to_raw(&path));
        let mut dirs = vec![(Location::Archive { container: Box::new(container), entry: RawPath::from_bytes(b"/".to_vec()) }, 0)];
        let mut seen = 0;
        while let Some((dir, depth)) = dirs.pop() {
            let Ok(entries) = vfs.list(&dir) else { continue };
            for e in entries {
                seen += 1;
                if seen > 200 {
                    return;
                }
                let n = e.name.as_bytes();
                assert!(
                    !n.is_empty() && n != b".." && n != b"." && !n.contains(&b'/') && !n.contains(&0),
                    "an entry named {:?}",
                    e.name.display_lossy()
                );
                let child = vfs.child(&dir, &e.name).unwrap();
                let read = vfs.read_at(&child, 0, 1 << 16);
                assert!(read.is_err() || read.unwrap().0.len() <= 1 << 16);
                if depth < 6 && e.kind == EntryKind::Dir {
                    dirs.push((child, depth + 1));
                } else if depth < 6 && filecraft_vfs::archive_format(n).is_some() {
                    dirs.push((Location::Archive { container: Box::new(child), entry: RawPath::from_bytes(b"/".to_vec()) }, depth + 1));
                }
            }
        }
        // Copied out: whatever the names say, nothing lands outside.
        let out = t.path().join("out/deep/here");
        std::fs::create_dir_all(&out).unwrap();
        let src = Location::Archive {
            container: Box::new(Location::Local(filecraft_platform::path_to_raw(&path))),
            entry: RawPath::from_bytes(b"/".to_vec()),
        };
        let dir = std::sync::Arc::new(filecraft_platform::DirHandle::open(&filecraft_platform::path_to_raw(&out)).unwrap());
        let _ = vfs.extract_into(&src, &dir, &mut Never);
        for d in ["out", "out/deep"] {
            assert_eq!(std::fs::read_dir(t.path().join(d)).unwrap().count(), 1, "something got out of the directory");
        }
        std::fs::remove_dir_all(t.path().join("out")).unwrap();
    });
    assert_eq!(std::fs::read_dir(&spool).unwrap().count(), 0, "no spool file stays");
}

struct Never;

impl filecraft_vfs::ExtractCtl for Never {
    fn cancelled(&self) -> bool {
        false
    }
    fn progress(&mut self, _: u64) {}
}

#[test]
fn time_zone_files() {
    let words: &[&[u8]] =
        &[b"TZif2", b"TZif\0", b"\nCET-1CEST,M3.5.0,M10.5.0/3\n", b"\n<+0545>-5:45\n", b"\n", b",J400/999", b"M13.6.8", b"-167:59:59"];
    fuzz("tzif", 40_000, words, |_, data| {
        let Some(z) = filecraft_platform::TimeZone::from_tzif(data) else { return };
        for t in [i64::MIN / 4, -2_000_000_000, 0, 1_000_000, 1_700_000_000, 4_102_444_800, 253_402_300_800, i64::MAX / 4] {
            let (_, month, day, h, m, s) = z.local(t);
            assert!((1..=12).contains(&month) && (1..=31).contains(&day) && h < 24 && m < 60 && s < 60, "{t}: {month}-{day} {h}:{m}:{s}");
        }
    });
    // The TZ variable takes the same rules as text.
    let mut r = Rng::new(5);
    let parts = ["CET", "<+03>", "-1", "+25", "CEST", ",M3.5.0", ",M10.5.0/3", ",J60", ",0", "/-167", ":59", "999999999999", "é", ",", "<", ""];
    for _ in 0..40_000 {
        let s: String = (0..r.below(8)).map(|_| parts[r.below(parts.len())]).collect();
        if let Some(z) = filecraft_platform::TimeZone::from_posix(&s) {
            let _ = (z.offset_at(0), z.offset_at(1_700_000_000), z.local(i64::MAX / 4));
        }
    }
}
