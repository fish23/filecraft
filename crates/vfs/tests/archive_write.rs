//! FC.05: pack (FC-PACK-01) and changing a local ZIP (D-27). The original stays intact until the
//! new archive is complete, verified and unchanged-checked; nothing is left behind.

use std::path::Path;

use filecraft_model::{ErrorCode, Location, RawPath};
use filecraft_testkit::TempDir;
use filecraft_vfs::{Choice, ExtractCtl, PackFormat, Vfs, ZipEdit, pack, zip_edit};

struct Ctl {
    cancel_after: Option<u64>,
}

impl ExtractCtl for Ctl {
    fn cancelled(&self) -> bool {
        self.cancel_after == Some(0)
    }
    fn progress(&mut self, _bytes: u64) {
        if let Some(n) = self.cancel_after.as_mut() {
            *n = n.saturating_sub(1);
        }
    }
}

fn go() -> Ctl {
    Ctl { cancel_after: None }
}

fn local(p: &Path) -> Location {
    Location::Local(filecraft_platform::path_to_raw(p))
}

fn arc(p: &Path, entry: &str) -> Location {
    Location::Archive { container: Box::new(local(p)), entry: RawPath::from_bytes(entry.as_bytes().to_vec()) }
}

fn names(v: &Vfs, loc: &Location) -> Vec<String> {
    let mut n: Vec<String> = v.list(loc).unwrap().iter().map(|e| e.name.display_lossy()).collect();
    n.sort();
    n
}

fn read(v: &Vfs, loc: &Location) -> Vec<u8> {
    v.with_reader(loc, 1 << 20, &mut |r| {
        let mut out = Vec::new();
        r.read_to_end(&mut out).map_err(|e| filecraft_platform::io_error(&e, "read"))?;
        Ok(out)
    })
    .unwrap()
}

fn hidden_leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".filecraft-"))
        .collect()
}

fn tree(t: &TempDir) {
    t.file("src/proj/a.txt", b"alpha");
    t.file("src/proj/sub/b.txt", b"beta");
    t.dir("src/proj/empty");
    std::os::unix::fs::symlink("a.txt", t.path().join("src/proj/link")).unwrap();
    let f = std::fs::File::options().write(true).open(t.path().join("src/proj/a.txt")).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
}

#[test]
fn pack_zip_and_tar_gz_and_read_them_back() {
    let t = TempDir::new("pack");
    tree(&t);
    let v = Vfs::unrestricted().with_spool_dir(t.dir("spool"));
    for (name, format) in [("p.zip", PackFormat::Zip), ("p.tar.gz", PackFormat::TarGz)] {
        let out = t.path().join("out").join(name);
        t.dir("out");
        let r = pack(&[t.path().join("src/proj")], &out, format, &mut go()).unwrap();
        assert!(r.failed.is_empty() && !r.cancelled, "{name}: {:?}", r.failed);
        assert_eq!(r.files, 2);
        assert_eq!(names(&v, &arc(&out, "/")), ["proj"], "{name}");
        assert_eq!(names(&v, &arc(&out, "/proj")), ["a.txt", "empty", "link", "sub"], "{name}");
        assert_eq!(read(&v, &arc(&out, "/proj/sub/b.txt")), b"beta", "{name}");
        let a = v.list(&arc(&out, "/proj")).unwrap().into_iter().find(|e| e.name.display_lossy() == "a.txt").unwrap();
        assert_eq!(a.modified_ns.known().map(|ns| ns / 1_000_000_000), Some(1_700_000_000), "{name}: time kept (ZIP via local time)");
        let link = v.list(&arc(&out, "/proj")).unwrap().into_iter().find(|e| e.name.display_lossy() == "link").unwrap();
        assert_eq!(link.kind, filecraft_model::EntryKind::Symlink, "{name}");
        assert!(hidden_leftovers(&t.path().join("out")).is_empty());
        let again = pack(&[t.path().join("src/proj")], &out, format, &mut go()).unwrap_err();
        assert_eq!(again.code, ErrorCode::AlreadyExists, "pack never replaces a file");
    }
}

#[test]
fn packing_into_a_source_directory_does_not_swallow_itself() {
    let t = TempDir::new("packself");
    tree(&t);
    let out = t.path().join("src/proj/inside.zip");
    pack(&[t.path().join("src/proj")], &out, PackFormat::Zip, &mut go()).unwrap();
    let v = Vfs::unrestricted().with_spool_dir(t.dir("spool"));
    assert_eq!(names(&v, &arc(&out, "/proj")), ["a.txt", "empty", "link", "sub"], "neither the archive nor its staging file is inside");
}

#[test]
fn a_cancelled_pack_leaves_nothing() {
    let t = TempDir::new("packcancel");
    t.file("src/big", &vec![7u8; 3 << 20]);
    let out = t.path().join("o.tar.gz");
    let r = pack(&[t.path().join("src/big")], &out, PackFormat::TarGz, &mut Ctl { cancel_after: Some(2) }).unwrap();
    assert!(r.cancelled);
    assert!(!out.exists());
    assert!(hidden_leftovers(t.path()).is_empty());
}

fn base_zip(t: &TempDir) -> std::path::PathBuf {
    t.file("in/x.txt", b"x");
    t.file("in/d/y.txt", b"y");
    let out = t.path().join("z.zip");
    pack(&[t.path().join("in/x.txt"), t.path().join("in/d")], &out, PackFormat::Zip, &mut go()).unwrap();
    std::fs::set_permissions(&out, std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
    out
}

#[test]
fn adding_files_into_a_zip_with_collision_choices() {
    let t = TempDir::new("zipadd");
    let z = base_zip(&t);
    t.file("new/x.txt", b"NEW");
    t.file("new/n.txt", b"n");
    t.file("new/d/z.txt", b"z");
    let v = || Vfs::unrestricted().with_spool_dir(t.path().join("spool"));
    t.dir("spool");
    let add = |dest: &str, srcs: &[&str]| ZipEdit::Add { dest: dest.as_bytes().to_vec(), sources: srcs.iter().map(|s| t.path().join(s)).collect() };
    let r = zip_edit(&z, &add("", &["new/x.txt", "new/n.txt"]), 1000, &mut go(), &mut |_| Choice::Skip).unwrap();
    assert_eq!(r.skipped, 1);
    assert_eq!(read(&v(), &arc(&z, "/x.txt")), b"x", "skip keeps the entry");
    assert_eq!(read(&v(), &arc(&z, "/n.txt")), b"n");
    zip_edit(&z, &add("", &["new/x.txt"]), 1000, &mut go(), &mut |name| {
        assert_eq!(name, b"x.txt");
        Choice::Overwrite
    })
    .unwrap();
    assert_eq!(read(&v(), &arc(&z, "/x.txt")), b"NEW");
    zip_edit(&z, &add("", &["new/d"]), 1000, &mut go(), &mut |_| Choice::Overwrite).unwrap();
    assert_eq!(names(&v(), &arc(&z, "/d")), ["y.txt", "z.txt"], "directories merge");
    zip_edit(&z, &add("d", &["new/n.txt"]), 1000, &mut go(), &mut |_| Choice::Overwrite).unwrap();
    assert_eq!(read(&v(), &arc(&z, "/d/n.txt")), b"n", "into a subdirectory");
    let before = std::fs::read(&z).unwrap();
    let r = zip_edit(&z, &add("", &["new/x.txt"]), 1000, &mut go(), &mut |_| Choice::Cancel).unwrap();
    assert!(r.cancelled);
    assert_eq!(std::fs::read(&z).unwrap(), before, "cancel changes nothing");
    let mode = std::fs::metadata(&z).unwrap().permissions();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777, 0o640, "the archive keeps its permissions");
    assert!(hidden_leftovers(t.path()).is_empty());
}

#[test]
fn mkdir_delete_and_rename_inside_a_zip() {
    let t = TempDir::new("zipedit");
    let z = base_zip(&t);
    t.dir("spool");
    let v = || Vfs::unrestricted().with_spool_dir(t.path().join("spool"));
    let never = &mut |_: &[u8]| -> Choice { panic!("no collision expected") };
    zip_edit(&z, &ZipEdit::Mkdir(b"made".to_vec()), 1000, &mut go(), never).unwrap();
    assert_eq!(names(&v(), &arc(&z, "/")), ["d", "made", "x.txt"]);
    assert_eq!(zip_edit(&z, &ZipEdit::Mkdir(b"d".to_vec()), 1000, &mut go(), never).unwrap_err().code, ErrorCode::AlreadyExists);
    zip_edit(&z, &ZipEdit::Rename { from: b"d".to_vec(), to: b"dd".to_vec() }, 1000, &mut go(), never).unwrap();
    assert_eq!(read(&v(), &arc(&z, "/dd/y.txt")), b"y", "a directory renames with its contents");
    assert_eq!(
        zip_edit(&z, &ZipEdit::Rename { from: b"x.txt".to_vec(), to: b"dd".to_vec() }, 1000, &mut go(), never).unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    zip_edit(&z, &ZipEdit::Delete(vec![b"dd".to_vec(), b"x.txt".to_vec()]), 1000, &mut go(), never).unwrap();
    assert_eq!(names(&v(), &arc(&z, "/")), ["made"]);
    let r = zip_edit(&z, &ZipEdit::Delete(vec![b"nope".to_vec()]), 1000, &mut go(), never).unwrap();
    assert_eq!(r.failed.len(), 1);
}

#[test]
fn a_zip_changed_meanwhile_is_not_replaced() {
    let t = TempDir::new("zipstale");
    let z = base_zip(&t);
    t.file("new/x.txt", b"NEW");
    let foreign = b"someone else wrote this".to_vec();
    let edit = ZipEdit::Add { dest: Vec::new(), sources: vec![t.path().join("new/x.txt")] };
    let e = zip_edit(&z, &edit, 1000, &mut go(), &mut |_| {
        std::fs::write(&z, &foreign).unwrap(); // another program writes while we work
        Choice::Overwrite
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration);
    assert_eq!(std::fs::read(&z).unwrap(), foreign, "their version is kept");
    assert!(hidden_leftovers(t.path()).is_empty());
}
