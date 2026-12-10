//! FC.05 (FC-VFS-01/02/03, D-07, D-25, D-27): ZIP, TAR and TAR.GZ as read-only directories,
//! nested archives through a bounded spool, hostile input within limits.

use std::io::Write;
use std::path::Path;

use filecraft_model::{Entry, EntryKind, ErrorCode, Location, RawPath};
use filecraft_testkit::TempDir;
use filecraft_vfs::{ArchiveLimits, ExtractCtl, Vfs};

// --- fixtures (independent of the code under test) ----------------------------------------

fn octal(field: &mut [u8], v: u64) {
    let s = format!("{v:0width$o}", width = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
}

/// One ustar header; `name` up to 100 bytes, typeflag as given.
fn header(name: &[u8], size: u64, typeflag: u8, link: &[u8], mtime: u64, mode: u32) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    octal(&mut h[100..108], u64::from(mode));
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], mtime);
    h[156] = typeflag;
    h[157..157 + link.len()].copy_from_slice(link);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    h
}

#[derive(Default)]
struct Tar(Vec<u8>);

impl Tar {
    fn raw(&mut self, name: &[u8], data: &[u8], typeflag: u8, link: &[u8]) -> &mut Self {
        self.0.extend_from_slice(&header(name, data.len() as u64, typeflag, link, 1_700_000_000, 0o644));
        self.0.extend_from_slice(data);
        self.0.resize(self.0.len().div_ceil(512) * 512, 0);
        self
    }
    fn file(&mut self, name: &str, data: &[u8]) -> &mut Self {
        self.raw(name.as_bytes(), data, b'0', b"")
    }
    fn dir(&mut self, name: &str) -> &mut Self {
        self.raw(name.as_bytes(), b"", b'5', b"")
    }
    /// GNU long name (`././@LongLink`, typeflag L) for the next member.
    fn long(&mut self, name: &str, data: &[u8]) -> &mut Self {
        let mut n = name.as_bytes().to_vec();
        n.push(0);
        self.raw(b"././@LongLink", &n, b'L', b"");
        self.raw(&name.as_bytes()[..90], data, b'0', b"")
    }
    /// pax `path` override for the next member.
    fn pax(&mut self, name: &str, data: &[u8]) -> &mut Self {
        let rec = |k: &str, v: &str| {
            let body = format!(" {k}={v}\n");
            let mut len = body.len() + 1;
            while format!("{len}{body}").len() != len {
                len += 1;
            }
            format!("{len}{body}")
        };
        let records = rec("path", name) + &rec("mtime", "1600000000.5");
        self.raw(b"PaxHeaders/x", records.as_bytes(), b'x', b"");
        self.raw(b"placeholder", data, b'0', b"")
    }
    fn done(&mut self) -> Vec<u8> {
        self.0.extend_from_slice(&[0u8; 1024]);
        std::mem::take(&mut self.0)
    }
}

fn gz(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = fc_zip::Writer::new();
    for (name, data) in entries {
        if name.ends_with('/') {
            w.add_directory(name).unwrap();
        } else {
            w.add(name, data, fc_zip::Compression::Deflated).unwrap();
        }
    }
    w.finish().unwrap()
}

fn sample_tar() -> Vec<u8> {
    Tar::default().file("a.txt", b"alpha").dir("dir/").file("dir/b.txt", b"beta!").file("implicit/c.txt", b"c").done()
}

// --- helpers --------------------------------------------------------------------------------

fn local(p: &Path) -> Location {
    Location::Local(RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec()))
}

fn arc(container: Location, entry: &str) -> Location {
    Location::Archive { container: Box::new(container), entry: RawPath::from_bytes(entry.as_bytes().to_vec()) }
}

fn names(entries: &[Entry]) -> Vec<String> {
    let mut v: Vec<String> = entries.iter().map(|e| e.name.display_lossy()).collect();
    v.sort();
    v
}

fn find<'a>(entries: &'a [Entry], name: &str) -> &'a Entry {
    entries.iter().find(|e| e.name.display_lossy() == name).unwrap_or_else(|| panic!("{name} missing"))
}

fn vfs(t: &TempDir) -> Vfs {
    Vfs::unrestricted().with_spool_dir(t.dir("spool"))
}

fn read_all(v: &Vfs, loc: &Location) -> Result<Vec<u8>, filecraft_model::FcError> {
    v.with_reader(loc, 1 << 20, &mut |r| {
        let mut out = Vec::new();
        r.read_to_end(&mut out).map_err(|e| filecraft_platform::io_error(&e, "read"))?;
        Ok(out)
    })
}

struct Ctl;
impl ExtractCtl for Ctl {
    fn cancelled(&self) -> bool {
        false
    }
    fn progress(&mut self, _bytes: u64) {}
}

// --- tests ----------------------------------------------------------------------------------

#[test]
fn the_three_formats_list_alike_with_implicit_directories() {
    let t = TempDir::new("arclist");
    let tar = sample_tar();
    t.file("s.tar", &tar);
    t.file("s.tar.gz", &gz(&tar));
    t.file("s.zip", &zip(&[("a.txt", b"alpha"), ("dir/", b""), ("dir/b.txt", b"beta!"), ("implicit/c.txt", b"c")]));
    let v = vfs(&t);
    for f in ["s.tar", "s.tar.gz", "s.zip"] {
        let root = arc(local(&t.path().join(f)), "/");
        let top = v.list(&root).unwrap_or_else(|e| panic!("{f}: {e:?}"));
        assert_eq!(names(&top), ["a.txt", "dir", "implicit"], "{f}");
        assert_eq!(find(&top, "a.txt").kind, EntryKind::File);
        assert_eq!(find(&top, "a.txt").size.known(), Some(5), "{f}");
        assert_eq!(find(&top, "implicit").kind, EntryKind::Dir, "{f}: a directory without its own entry");
        let dir = v.list(&arc(local(&t.path().join(f)), "/dir")).unwrap();
        assert_eq!(names(&dir), ["b.txt"], "{f}");
        let also = v.list(&arc(local(&t.path().join(f)), "dir")).unwrap();
        assert_eq!(names(&also), ["b.txt"], "{f}: the leading slash is optional");
        assert_eq!(read_all(&v, &arc(local(&t.path().join(f)), "/dir/b.txt")).unwrap(), b"beta!", "{f}");
    }
    let tar_top = v.list(&arc(local(&t.path().join("s.tar")), "/")).unwrap();
    assert_eq!(find(&tar_top, "a.txt").modified_ns.known(), Some(1_700_000_000_000_000_000), "tar mtime is UTC seconds");
    assert_eq!(find(&tar_top, "a.txt").mode.known(), Some(0o644));
}

#[test]
fn long_names_pax_and_raw_bytes_survive() {
    let t = TempDir::new("arcnames");
    let long = format!("{}/deep.txt", "d".repeat(120));
    let tar = Tar::default().long(&long, b"L").pax("pax name.txt", b"P").raw(b"bad\xffname", b"X", b'0', b"").done();
    t.file("n.tar.gz", &gz(&tar));
    let v = vfs(&t);
    let root = arc(local(&t.path().join("n.tar.gz")), "/");
    let top = v.list(&root).unwrap();
    assert!(top.iter().any(|e| e.name.as_bytes() == b"bad\xffname"), "non-UTF-8 name byte-exact");
    let pax = find(&top, "pax name.txt");
    assert_eq!(pax.modified_ns.known(), Some(1_600_000_000_500_000_000), "pax mtime with fraction");
    let deep = v.list(&arc(local(&t.path().join("n.tar.gz")), &format!("/{}", "d".repeat(120)))).unwrap();
    assert_eq!(names(&deep), ["deep.txt"]);
}

#[test]
fn navigation_into_and_out_of_archives() {
    let t = TempDir::new("arcnav");
    t.file("x/s.zip", &zip(&[("dir/b.txt", b"b")]));
    let v = vfs(&t);
    let file = local(&t.path().join("x/s.zip"));
    let root = arc(file.clone(), "/");
    let dir = v.child(&root, &RawPath::from_bytes(b"dir".to_vec())).unwrap();
    assert_eq!(dir, arc(file.clone(), "/dir"));
    let (up, name) = v.parent(&dir).unwrap();
    assert_eq!((up, name.display_lossy()), (root.clone(), "dir".to_owned()));
    let (out, name) = v.parent(&root).unwrap();
    assert_eq!(out, local(&t.path().join("x")), "the parent of an archive root is the directory holding the archive");
    assert_eq!(name.display_lossy(), "s.zip");
    assert!(filecraft_vfs::archive_format(b"a.ZIP").is_some());
    assert!(filecraft_vfs::archive_format(b"a.tgz").is_some());
    assert!(filecraft_vfs::archive_format(b"a.tar.gz").is_some());
    assert!(filecraft_vfs::archive_format(b"a.tar").is_some());
    assert!(filecraft_vfs::archive_format(b"a.txt").is_none());
}

#[test]
fn nested_archives_through_the_spool() {
    let t = TempDir::new("arcnest");
    let inner = gz(&Tar::default().file("x.txt", b"inside").done());
    let middle = zip(&[("inner.tar.gz", &inner)]);
    t.file("outer.tar", &Tar::default().file("m/middle.zip", &middle).done());
    let v = vfs(&t);
    let outer = arc(local(&t.path().join("outer.tar")), "/");
    let middle_root =
        arc(v.child(&v.child(&outer, &RawPath::from_bytes(b"m".to_vec())).unwrap(), &RawPath::from_bytes(b"middle.zip".to_vec())).unwrap(), "/");
    let inner_root = arc(v.child(&middle_root, &RawPath::from_bytes(b"inner.tar.gz".to_vec())).unwrap(), "/");
    assert_eq!(inner_root.archive_depth(), 3);
    assert_eq!(names(&v.list(&inner_root).unwrap()), ["x.txt"]);
    assert_eq!(read_all(&v, &v.child(&inner_root, &RawPath::from_bytes(b"x.txt".to_vec())).unwrap()).unwrap(), b"inside");
    let spool: Vec<_> = std::fs::read_dir(t.path().join("spool")).unwrap().collect();
    assert!(spool.is_empty(), "spooled data lives only in unlinked files: nothing stays on disk");
}

#[test]
fn nesting_depth_is_five_by_default_and_adjustable_to_ten() {
    let t = TempDir::new("arcdepth");
    let mut data = zip(&[("leaf.txt", b"leaf")]);
    for _ in 0..6 {
        data = zip(&[("n.zip", &data)]);
    }
    t.file("n.zip", &data);
    let at_depth = |v: &Vfs, depth: usize| {
        let mut loc = arc(local(&t.path().join("n.zip")), "/");
        for _ in 1..depth {
            loc = arc(v.child(&loc, &RawPath::from_bytes(b"n.zip".to_vec())).unwrap(), "/");
        }
        v.list(&loc)
    };
    let v = vfs(&t);
    assert!(at_depth(&v, 5).is_ok());
    assert_eq!(at_depth(&v, 6).unwrap_err().code, ErrorCode::LimitExceeded, "default depth 5");
    let v = vfs(&t).with_archive_limits(ArchiveLimits::default().with_depth(10));
    assert!(at_depth(&v, 7).is_ok());
    assert_eq!(ArchiveLimits::default().with_depth(50).max_depth, 10, "the setting stops at 10");
    assert_eq!(ArchiveLimits::default().with_depth(0).max_depth, 1);
}

#[test]
fn hostile_names_are_never_listed_or_extracted_outside() {
    let t = TempDir::new("archostile");
    let tar = Tar::default()
        .file("../evil.txt", b"x")
        .file("/abs.txt", b"x")
        .file("ok/../../evil2.txt", b"x")
        .file("good.txt", b"g")
        .file("good.txt", b"second")
        .raw(b"link", b"", b'2', b"/tmp")
        .file("link/pwned.txt", b"x")
        .raw(b"hard", b"", b'1', b"good.txt")
        .raw(b"fifo", b"", b'6', b"")
        .done();
    t.file("h.tar", &tar);
    let v = vfs(&t);
    let root = arc(local(&t.path().join("h.tar")), "/");
    let top = v.list(&root).unwrap();
    assert_eq!(names(&top), ["abs.txt", "fifo", "good.txt", "hard", "link"], "`..` names dropped, absolute made relative, duplicates once");
    assert_eq!(find(&top, "link").kind, EntryKind::Symlink);
    assert_eq!(read_all(&v, &arc(local(&t.path().join("h.tar")), "/good.txt")).unwrap(), b"second", "the later duplicate wins, as tar extracts it");
    let out = t.dir("out");
    let report = v.extract(&root, &out, &mut Ctl).unwrap();
    assert!(std::fs::symlink_metadata(out.join("link")).unwrap().file_type().is_symlink(), "symlinks are extracted as symlinks");
    assert!(!Path::new("/tmp/pwned.txt").exists() || std::fs::read(Path::new("/tmp/pwned.txt")).unwrap() != b"x");
    assert!(!t.path().join("evil.txt").exists() && !t.path().join("evil2.txt").exists());
    assert_eq!(std::fs::read(out.join("good.txt")).unwrap(), b"second");
    let failed: Vec<String> = report.failed.iter().map(|(p, _)| p.display_lossy()).collect();
    assert!(failed.iter().any(|p| p.ends_with("fifo")), "special files are refused: {failed:?}");
    assert!(failed.iter().any(|p| p.ends_with("pwned.txt")), "nothing is written through a symlink: {failed:?}");
}

#[test]
fn limits_fail_closed() {
    let t = TempDir::new("arclimits");
    t.file("many.zip", &zip(&[("1", b"1"), ("2", b"2"), ("3", b"3"), ("4", b"4")]));
    let big = vec![0u8; 3 << 20];
    t.file("bomb.tar.gz", &gz(&Tar::default().file("zeros", &big).done()));
    t.file("bomb.zip", &zip(&[("zeros", &big)]));
    let limits = ArchiveLimits { max_entries: 3, max_total_bytes: 1 << 20, max_entry_bytes: 1 << 20, ..ArchiveLimits::default() };
    let v = vfs(&t).with_archive_limits(limits);
    let e = v.list(&arc(local(&t.path().join("many.zip")), "/")).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "{e:?}");
    let e = v.list(&arc(local(&t.path().join("bomb.tar.gz")), "/")).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "a TAR.GZ that expands past the budget: {e:?}");
    let e = read_all(&v, &arc(local(&t.path().join("bomb.zip")), "/zeros")).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "an entry over the per-entry limit: {e:?}");
    let ratio = ArchiveLimits { max_ratio: 10, ..ArchiveLimits::default() };
    let e = vfs(&t).with_archive_limits(ratio).list(&arc(local(&t.path().join("bomb.tar.gz")), "/")).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "compression ratio as a second signal: {e:?}");
}

#[test]
fn broken_archives_are_errors_never_panics() {
    let t = TempDir::new("arcbroken");
    let tar = sample_tar();
    let samples = [("t.tar", tar.clone()), ("t.tar.gz", gz(&tar)), ("t.zip", zip(&[("a.txt", b"alpha"), ("dir/b.txt", b"beta!")]))];
    let v = vfs(&t);
    for (name, data) in &samples {
        for cut in (0..data.len()).step_by(7).chain([1, 2, 10, 100, 511, 512, 513]) {
            let p = t.file(format!("cut/{cut}-{name}"), &data[..cut.min(data.len())]);
            let root = arc(local(&p), "/");
            if let Ok(entries) = v.list(&root) {
                for e in entries {
                    let _ = read_all(&v, &v.child(&root, &e.name).unwrap());
                }
            }
        }
        let mut garbage = data.clone();
        for (i, b) in garbage.iter_mut().enumerate() {
            if i % 13 == 5 {
                *b ^= 0x5a;
            }
        }
        let p = t.file(format!("garbage-{name}"), &garbage);
        let _ = v.list(&arc(local(&p), "/"));
    }
    let e = v.list(&arc(local(&t.file("plain.txt", b"not an archive at all")), "/")).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
}

#[test]
fn extraction_of_a_subtree_keeps_structure_content_and_times() {
    let t = TempDir::new("arcextract");
    let tar = sample_tar();
    t.file("s.tar.gz", &gz(&tar));
    t.file("s.zip", &zip(&[("dir/b.txt", b"beta!"), ("dir/sub/c.txt", b"c")]));
    let v = vfs(&t);
    let out = t.dir("o1");
    let r = v.extract(&arc(local(&t.path().join("s.tar.gz")), "/dir"), &out, &mut Ctl).unwrap();
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!(std::fs::read(out.join("dir/b.txt")).unwrap(), b"beta!");
    let mtime = std::fs::metadata(out.join("dir/b.txt")).unwrap().modified().unwrap();
    assert_eq!(mtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000, "times kept");
    let out = t.dir("o2");
    v.extract(&arc(local(&t.path().join("s.zip")), "/dir"), &out, &mut Ctl).unwrap();
    assert_eq!(std::fs::read(out.join("dir/sub/c.txt")).unwrap(), b"c");
    let out = t.dir("o3");
    v.extract(&arc(local(&t.path().join("s.zip")), "/dir/b.txt"), &out, &mut Ctl).unwrap();
    assert_eq!(std::fs::read(out.join("b.txt")).unwrap(), b"beta!", "a single file lands as itself");
}

#[test]
fn a_changed_archive_is_read_again() {
    let t = TempDir::new("arcchange");
    let p = t.file("c.zip", &zip(&[("one", b"1")]));
    let v = vfs(&t);
    let root = arc(local(&p), "/");
    assert_eq!(names(&v.list(&root).unwrap()), ["one"]);
    std::fs::write(&p, zip(&[("one", b"1"), ("two", b"22")])).unwrap();
    assert_eq!(names(&v.list(&root).unwrap()), ["one", "two"], "the cached index follows the file's identity");
}

#[test]
fn automation_roots_cover_the_container() {
    let t = TempDir::new("arcroots");
    let inside = t.file("in/a.zip", &zip(&[("x", b"x")]));
    let outside = t.file("out/b.zip", &zip(&[("y", b"y")]));
    let root = filecraft_platform::Root::open(&RawPath::from_bytes(t.path().join("in").as_os_str().as_encoded_bytes().to_vec())).unwrap();
    let v = Vfs::rooted(vec![root]).with_spool_dir(t.dir("spool"));
    assert_eq!(names(&v.list(&arc(local(&inside), "/")).unwrap()), ["x"]);
    assert_eq!(v.list(&arc(local(&outside), "/")).unwrap_err().code, ErrorCode::OutsideRoot);
}

#[test]
fn gnu_tar_output_reads_back_when_tar_is_installed() {
    let t = TempDir::new("arcgnu");
    t.file("src/a.txt", b"alpha");
    t.file("src/sub/b.txt", b"beta");
    std::os::unix::fs::symlink("a.txt", t.path().join("src/l")).unwrap();
    let out = t.path().join("g.tar.gz");
    let ok = std::process::Command::new("tar").arg("-czf").arg(&out).arg("-C").arg(t.path().join("src")).arg(".").status();
    if !ok.is_ok_and(|s| s.success()) {
        eprintln!("NOT RUN: no tar binary");
        return;
    }
    let v = vfs(&t);
    let root = arc(local(&out), "/");
    assert_eq!(names(&v.list(&root).unwrap()), ["a.txt", "l", "sub"]);
    assert_eq!(read_all(&v, &arc(local(&out), "/sub/b.txt")).unwrap(), b"beta");
}
