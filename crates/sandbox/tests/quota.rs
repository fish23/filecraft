//! SB-T05 (FC-SB-05, §5a.5): the storage quota counts everything the sandbox keeps on disk, is
//! reserved before writing (a known size whole, a stream by 4 MiB blocks), is released when a
//! write fails, holds for concurrent writers, and leaves the disk its reserve; a real ENOSPC
//! interrupts a write cleanly.
#![cfg(target_os = "linux")]

mod common;

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};

use common::{fixture, raw, read, v};
use filecraft_model::{ErrorCode, FcError};
use filecraft_sandbox::{CreateOptions, DiskReserve, MIN_QUOTA, Mode, Sandbox, Store, WriteOptions};
use filecraft_testkit::TempDir;

const MIB: u64 = 1 << 20;
const NO_RESERVE: DiskReserve = DiskReserve { min_bytes: 0, percent: 0 };

/// `n` bytes of a stream whose length nobody knows in advance; counts what was read.
struct Stream {
    left: u64,
    read: Arc<std::sync::atomic::AtomicU64>,
    /// Runs before the first read (another process acting while the write is under way).
    first: Option<Box<dyn FnOnce()>>,
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(f) = self.first.take() {
            f();
        }
        let n = usize::try_from(self.left.min(buf.len() as u64)).unwrap();
        buf[..n].fill(0x5a);
        self.left -= n as u64;
        self.read.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

fn stream(n: u64) -> (Stream, Arc<std::sync::atomic::AtomicU64>) {
    let read = Arc::new(std::sync::atomic::AtomicU64::new(0));
    (Stream { left: n, read: read.clone(), first: None }, read)
}

fn small(store: &Store, base: &Path) -> Sandbox {
    store.create(&raw(base), &CreateOptions { quota: MIN_QUOTA, label: None }).unwrap()
}

fn sized(n: u64) -> WriteOptions {
    WriteOptions { size_hint: Some(n), ..WriteOptions::default() }
}

fn write_n(sb: &mut Sandbox, path: &str, n: u64, opts: &WriteOptions) -> Result<(), FcError> {
    sb.write_file(&v(path), &mut stream(n).0, opts)
}

/// What the files of a directory tree occupy: max(size, allocated blocks) each (§5a.5).
fn allocated(dir: &Path) -> u64 {
    let mut total = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let m = std::fs::symlink_metadata(&p).unwrap();
        total += if m.is_dir() { allocated(&p) } else { m.len().max(m.blocks() * 512) };
    }
    total
}

fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |rd| rd.count())
}

fn sb_dir(store: &Store, sb: &Sandbox) -> PathBuf {
    store.path().join(sb.id().as_hex())
}

#[test]
fn used_counts_everything_the_sandbox_keeps_on_disk() {
    let fx = fixture("sbq-used");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(NO_RESERVE);
    let mut sb = small(&store, &fx.base);
    write_n(&mut sb, "one.bin", MIB, &sized(MIB)).unwrap();
    write_n(&mut sb, "tiny", 10, &WriteOptions::default()).unwrap();
    for i in 0..50 {
        sb.create_dir(&v(&format!("docs/deep/d{i:02}"))).unwrap();
    }
    sb.rename(&v("docs"), &v("moved")).unwrap();
    let dir = sb_dir(&store, &sb);
    let live = sb.info().used;
    assert!(live >= allocated(&dir), "live usage {live} covers what is on disk {}", allocated(&dir));
    assert!(live >= MIB + 10, "{live}");
    let id = sb.id();
    sb.close().unwrap();
    let closed = store.info(id).unwrap().used;
    assert!(closed >= allocated(&dir) && closed <= allocated(&dir) + (64 << 10), "{closed} vs {}", allocated(&dir));
    let reopened = store.open_sandbox(id, Mode::Write).unwrap();
    assert!(reopened.info().used >= allocated(&dir), "recounted at open");
}

#[test]
fn a_known_size_over_the_quota_is_refused_before_anything_is_written() {
    let fx = fixture("sbq-known");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(NO_RESERVE);
    let mut sb = small(&store, &fx.base);
    write_n(&mut sb, "a.bin", 40 * MIB, &sized(40 * MIB)).unwrap();
    let (g, used, dir) = (sb.generation(), sb.info().used, sb_dir(&store, &sb));
    let blobs = files(&dir.join("blobs"));
    let (mut s, read) = stream(30 * MIB);
    let e = sb.write_file(&v("b.bin"), &mut s, &sized(30 * MIB)).unwrap_err();
    assert_eq!(e.code, ErrorCode::QuotaExceeded);
    for k in ["quota", "used", "needed"] {
        assert!(e.details.get(k).and_then(|x| x.as_u64()).is_some(), "details carry {k}: {:?}", e.details);
    }
    assert_eq!(read.load(std::sync::atomic::Ordering::Relaxed), 0, "refused before reading the data");
    assert_eq!(sb.generation(), g);
    assert_eq!(sb.info().used, used);
    assert_eq!(files(&dir.join("blobs")), blobs);
    assert_eq!(files(&dir.join("staging")), 0);
}

#[test]
fn a_stream_stops_at_the_quota_and_its_reservation_is_released() {
    let fx = fixture("sbq-stream");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(NO_RESERVE);
    let mut sb = small(&store, &fx.base);
    write_n(&mut sb, "a.bin", 40 * MIB, &sized(40 * MIB)).unwrap();
    let (g, used, dir) = (sb.generation(), sb.info().used, sb_dir(&store, &sb));
    let (mut s, read) = stream(80 * MIB);
    let e = sb.write_file(&v("b.bin"), &mut s, &WriteOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::QuotaExceeded);
    let n = read.load(std::sync::atomic::Ordering::Relaxed);
    assert!(n <= 28 * MIB, "stopped within a block of the quota, read {n}");
    assert_eq!((sb.generation(), sb.info().used, sb.quota().reserved()), (g, used, 0), "nothing kept, nothing still reserved");
    assert_eq!(files(&dir.join("staging")), 0);
    assert_eq!(common::kind(&sb, "b.bin"), None);
    write_n(&mut sb, "c.bin", 10 * MIB, &WriteOptions::default()).expect("the space is available again");
}

#[test]
fn freed_space_is_counted_back() {
    let fx = fixture("sbq-free");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(NO_RESERVE);
    let mut sb = small(&store, &fx.base);
    let empty = sb.info().used;
    write_n(&mut sb, "a.bin", 40 * MIB, &sized(40 * MIB)).unwrap();
    sb.remove(&v("a.bin")).unwrap();
    assert!(sb.info().used < empty + MIB, "{} after removing", sb.info().used);
    write_n(&mut sb, "a.bin", 40 * MIB, &sized(40 * MIB)).unwrap();
    let opts = WriteOptions { replace: true, ..sized(20 * MIB) };
    write_n(&mut sb, "a.bin", 20 * MIB, &opts).expect("old 40 + new 20 fit; the old blob goes after the commit");
    assert!(sb.info().used < empty + 21 * MIB, "{}", sb.info().used);
    assert_eq!(read(&sb, "a.bin").len() as u64, 20 * MIB);
}

#[test]
fn concurrent_reservations_never_exceed_the_quota() {
    let fx = fixture("sbq-conc");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(NO_RESERVE);
    let sb = small(&store, &fx.base);
    let q = sb.quota();
    let free = q.limit() - q.used();
    let threads = 16;
    let barrier = Arc::new(Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let (q, barrier) = (q.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                let r = q.reserve(8 * MIB);
                barrier.wait();
                r.is_ok()
            })
        })
        .collect();
    let granted = handles.into_iter().map(|h| h.join().unwrap()).filter(|&ok| ok).count() as u64;
    assert_eq!(granted, free / (8 * MIB), "exactly what fits, never more");
    assert_eq!(q.reserved(), 0, "every reservation released with its holder");
    let held = q.reserve(free).unwrap();
    assert_eq!(q.reserve(1).err().map(|e| e.code), Some(ErrorCode::QuotaExceeded));
    drop(held);
    assert!(q.reserve(1).is_ok());
}

#[test]
fn the_defaults_are_the_approved_ones() {
    let d = DiskReserve::default();
    assert_eq!((d.min_bytes, d.percent), (1 << 30, 5), "D-18: max(1 GiB, 5 %)");
    assert_eq!(filecraft_sandbox::DEFAULT_QUOTA, 2 << 30, "D-18: 2 GiB");
    assert_eq!(MIN_QUOTA, 64 << 20, "§5a.5: 64 MiB");
}

#[test]
fn writes_leave_the_disk_its_reserve() {
    let fx = fixture("sbq-disk");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(DiskReserve { min_bytes: u64::MAX / 4, percent: 5 });
    let mut sb = small(&store, &fx.base);
    let g = sb.generation();
    let e = write_n(&mut sb, "a.bin", MIB, &sized(MIB)).unwrap_err();
    assert_eq!(e.code, ErrorCode::InsufficientSpace);
    assert!(e.details.get("reserve").is_some() && e.details.get("free").is_some(), "{:?}", e.details);
    assert_eq!(sb.create_dir(&v("d")).unwrap_err().code, ErrorCode::InsufficientSpace, "records need space too");
    assert_eq!(sb.generation(), g);
    assert_eq!(read(&sb, "a.txt"), b"alpha", "reading still works");
    let all = Store::open(fx.store.path()).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 100 });
    let mut sb2 = small(&all, &fx.base);
    assert_eq!(write_n(&mut sb2, "x", 1, &WriteOptions::default()).unwrap_err().code, ErrorCode::InsufficientSpace);
}

/// Runs `scenario` in a child inside a new mount namespace, the store on a `size` tmpfs.
fn on_small_disk(scenario: &str, size: &str) {
    let base = TempDir::new("sbq-enospc-base");
    base.file("a.txt", b"alpha");
    let mnt = TempDir::new("sbq-enospc-mnt");
    let exe = std::env::current_exe().unwrap();
    let script = format!(
        "mount -t tmpfs -o size={size} fc {mnt} && exec {exe} enospc_child --exact --ignored --nocapture --test-threads=1",
        mnt = mnt.path().display(),
        exe = exe.display()
    );
    let out = Command::new("unshare")
        .args(["-rm", "sh", "-c", &script])
        .env("FC_SB_ENOSPC", format!("{scenario}|{}|{}", base.path().display(), mnt.path().display()))
        .output()
        .expect("BLOCKED: unshare(1) is needed for the ENOSPC tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}

#[test]
#[ignore = "child process of the ENOSPC tests"]
fn enospc_child() {
    let Ok(spec) = std::env::var("FC_SB_ENOSPC") else { return };
    let mut it = spec.split('|');
    let (scenario, base, mnt) = (it.next().unwrap(), PathBuf::from(it.next().unwrap()), PathBuf::from(it.next().unwrap()));
    let store = Store::open(&mnt.join("sandboxes")).unwrap().with_disk_reserve(NO_RESERVE);
    let mut sb = small(&store, &base);
    let id = sb.id();
    let dir = sb_dir(&store, &sb);
    let g = sb.generation();
    match scenario {
        "stream" => {
            // The disk check passes; then another writer takes all but 1 MiB, so the kernel's
            // ENOSPC hits inside the first 4 MiB block, between two checks.
            let filler = mnt.join("filler");
            let (mut s, _) = stream(40 * MIB);
            s.first = Some(Box::new(move || {
                let (free, _) = filecraft_platform::DirHandle::open(&raw(filler.parent().unwrap())).unwrap().fs_space().unwrap();
                std::fs::write(&filler, vec![1u8; usize::try_from(free - MIB).unwrap()]).unwrap();
            }));
            let e = sb.write_file(&v("big.bin"), &mut s, &WriteOptions::default()).unwrap_err();
            assert_eq!(e.code, ErrorCode::NoSpace, "{e:?}");
            std::fs::remove_file(mnt.join("filler")).unwrap();
        }
        "stream_check" => {
            let e = write_n(&mut sb, "big.bin", 40 * MIB, &WriteOptions::default()).unwrap_err();
            assert_eq!(e.code, ErrorCode::InsufficientSpace, "stopped by the check before the kernel's ENOSPC: {e:?}");
        }
        "preflight" => {
            let (mut s, read) = stream(40 * MIB);
            let e = sb.write_file(&v("big.bin"), &mut s, &sized(40 * MIB)).unwrap_err();
            assert_eq!(e.code, ErrorCode::InsufficientSpace, "{e:?}");
            assert_eq!(read.load(std::sync::atomic::Ordering::Relaxed), 0);
        }
        _ => unreachable!(),
    }
    assert_eq!(sb.generation(), g);
    assert_eq!(files(&dir.join("staging")), 0, "the partial blob is gone");
    assert_eq!(sb.quota().reserved(), 0);
    write_n(&mut sb, "small.txt", 1024, &WriteOptions::default()).expect("space again after the cleanup");
    sb.close().unwrap();
    let sb = store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "small.txt").len(), 1024);
    assert_eq!(read(&sb, "a.txt"), b"alpha");
}

#[test]
fn a_real_enospc_interrupts_a_stream_cleanly() {
    on_small_disk("stream", "16m");
}

#[test]
fn a_stream_outgrowing_the_disk_is_stopped_by_the_block_check() {
    on_small_disk("stream_check", "16m");
}

#[test]
fn a_known_size_larger_than_the_free_space_is_refused_up_front() {
    on_small_disk("preflight", "16m");
}
