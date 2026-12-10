//! FC-REN-01/02 (D-30): Total Commander masks, preview without I/O, two-phase apply with swaps,
//! cycles and rollback; the journal restores names after a crash.

use filecraft_model::{ErrorCode, RawPath};
use filecraft_ops::rename::{Case, Item, RenameSpec, Renamer, apply, preview};
use filecraft_platform::TimeZone;
use filecraft_testkit::TempDir;

fn raw(s: &str) -> RawPath {
    RawPath::from_bytes(s.as_bytes().to_vec())
}

fn file(name: &str) -> Item {
    // 2024-03-05 14:07:09 UTC
    Item { name: raw(name), is_dir: false, mtime_ns: Some(1_709_647_629_000_000_000) }
}

fn new(spec: RenameSpec, items: &[Item]) -> Vec<String> {
    let r = Renamer::new(spec, TimeZone::utc()).unwrap();
    items.iter().enumerate().map(|(i, it)| r.new_name(it, i).map(|n| n.display_lossy()).unwrap_or_else(|e| format!("ERR {}", e.message))).collect()
}

#[test]
fn masks_like_total_commander() {
    let items = [file("vac-sick-leave request form 03-10-08.xls"), file("photo.JPG"), file(".bashrc"), file("archive.tar.gz")];
    let s = |n: &str, e: &str| RenameSpec { name_mask: n.into(), ext_mask: e.into(), ..RenameSpec::default() };
    assert_eq!(new(RenameSpec::default(), &items[..2]), ["vac-sick-leave request form 03-10-08.xls", "photo.JPG"], "[N].[E] keeps names");
    assert_eq!(new(s("[N1-3]", "[E]"), &items[..2]), ["vac.xls", "pho.JPG"]);
    assert_eq!(new(s("[N5-]", "[E]"), &items[1..2]), ["o.JPG"]);
    assert_eq!(new(s("[N2]", "[E1]"), &items[1..2]), ["h.J"]);
    assert_eq!(new(s("img_[C]", "[E]"), &items[..2]), ["img_1.xls", "img_2.JPG"]);
    let counter = RenameSpec { name_mask: "[C]-[N]".into(), counter_start: 8, counter_step: 2, counter_digits: 3, ..RenameSpec::default() };
    assert_eq!(new(counter, &items[1..2]), ["008-photo.JPG"]);
    assert_eq!(new(s("[YMD]_[hms]_[N]", "[E]"), &items[1..2]), ["20240305_140709_photo.JPG"]);
    assert_eq!(new(s("[Y]-[M]-[D] [h][m][s]", ""), &items[1..2]), ["2024-03-05 140709"], "empty extension mask drops the dot");
    assert_eq!(new(s("[[[N]]]", "[E]"), &items[1..2]), ["[photo].JPG"], "[[ and ]] are brackets");
    assert_eq!(new(RenameSpec::default(), &items[2..3]), [".bashrc"], "a leading dot is not an extension");
    assert_eq!(new(s("[N]", "x"), &items[3..4]), ["archive.tar.x"], "only the last extension");
    assert!(new(s("[Q]", "[E]"), &items[1..2])[0].starts_with("ERR unknown mask"));
    assert!(new(s("[N", "[E]"), &items[1..2])[0].starts_with("ERR unclosed"));
}

#[test]
fn search_replace_is_plain_text_unless_regex_is_asked_for() {
    let items = [file("vac-sick-leave request form 03-10-08.xls"), file("a.b.c.txt")];
    let plain = RenameSpec { search: "vac".into(), replace: "vacation".into(), ..RenameSpec::default() };
    assert_eq!(new(plain, &items[..1]), ["vacation-sick-leave request form 03-10-08.xls"], "the example from the mockup");
    let dots = RenameSpec { search: ".".into(), replace: "_".into(), ..RenameSpec::default() };
    assert_eq!(new(dots, &items[1..]), ["a_b_c_txt"], "plain text: `.` is a dot, not any character");
    let dollar = RenameSpec { search: "a".into(), replace: "$1".into(), ..RenameSpec::default() };
    assert_eq!(new(dollar, &items[1..]), ["$1.b.c.txt"], "plain replace text is literal");
    let re = RenameSpec { search: r"(\d+)-(\d+)-(\d+)".into(), replace: "$3$2$1".into(), regex: true, ..RenameSpec::default() };
    assert_eq!(new(re, &items[..1]), ["vac-sick-leave request form 081003.xls"]);
    let case = RenameSpec { search: "VAC".into(), replace: "x".into(), case_sensitive: true, ..RenameSpec::default() };
    assert_eq!(new(case, &items[..1]), ["vac-sick-leave request form 03-10-08.xls"], "case-sensitive search finds nothing");
    assert!(
        Renamer::new(RenameSpec { search: "(".into(), regex: true, ..RenameSpec::default() }, TimeZone::utc()).is_err(),
        "a bad regex is refused"
    );
    assert!(Renamer::new(RenameSpec { search: "(".into(), ..RenameSpec::default() }, TimeZone::utc()).is_ok(), "the same text is fine as plain text");
}

#[test]
fn case_conversion_and_invalid_results() {
    let items = [file("hello wORLD.TxT")];
    let c = |case| RenameSpec { case, ..RenameSpec::default() };
    assert_eq!(new(c(Case::Lower), &items), ["hello world.txt"]);
    assert_eq!(new(c(Case::Upper), &items), ["HELLO WORLD.TXT"]);
    assert_eq!(new(c(Case::FirstUpper), &items), ["Hello world.txt"]);
    assert_eq!(new(c(Case::WordsUpper), &items), ["Hello World.Txt"]);
    let slash = RenameSpec { search: " ".into(), replace: "/".into(), ..RenameSpec::default() };
    assert!(new(slash, &items)[0].starts_with("ERR"), "no separators in a name");
    let empty = RenameSpec { name_mask: String::new(), ext_mask: String::new(), ..RenameSpec::default() };
    assert!(new(empty, &items)[0].starts_with("ERR"));
    let bad = Item { name: RawPath::from_bytes(b"bad\xffname.txt".to_vec()), is_dir: false, mtime_ns: None };
    assert_eq!(new(RenameSpec::default(), std::slice::from_ref(&bad)), ["bad\u{fffd}name.txt"], "kept as is");
    assert!(new(RenameSpec { case: Case::Upper, ..RenameSpec::default() }, &[bad])[0].starts_with("ERR"), "never lossy");
}

#[test]
fn preview_reports_collisions_within_the_batch_and_with_others() {
    let r = Renamer::new(RenameSpec { name_mask: "same".into(), ..RenameSpec::default() }, TimeZone::utc()).unwrap();
    let rows = preview(&r, &[file("a.txt"), file("b.txt")], &[]);
    assert!(rows.iter().all(|r| r.new.as_ref().is_err_and(|e| e.code == ErrorCode::AlreadyExists)));
    let r = Renamer::new(RenameSpec { name_mask: "taken".into(), ..RenameSpec::default() }, TimeZone::utc()).unwrap();
    let rows = preview(&r, &[file("a.txt")], &[raw("taken.txt")]);
    assert!(rows[0].new.as_ref().is_err_and(|e| e.message.contains("not being renamed")));
}

#[test]
fn apply_swaps_cycles_and_case_only_changes() {
    let t = TempDir::new("ren");
    t.file("a", b"A");
    t.file("b", b"B");
    t.file("c", b"C");
    t.file("x.TXT", b"X");
    let pairs = vec![(raw("a"), raw("b")), (raw("b"), raw("c")), (raw("c"), raw("a")), (raw("x.TXT"), raw("x.txt"))];
    let done = apply(t.path(), &pairs, Some(&t.dir("journal"))).unwrap();
    assert_eq!(done.done.len(), 4);
    assert_eq!(std::fs::read(t.path().join("b")).unwrap(), b"A", "a cycle a→b→c→a");
    assert_eq!(std::fs::read(t.path().join("c")).unwrap(), b"B");
    assert_eq!(std::fs::read(t.path().join("a")).unwrap(), b"C");
    assert_eq!(std::fs::read(t.path().join("x.txt")).unwrap(), b"X");
    let leftovers: Vec<_> = std::fs::read_dir(t.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".filecraft-ren"))
        .collect();
    assert!(leftovers.is_empty());
    assert_eq!(std::fs::read_dir(t.path().join("journal")).unwrap().count(), 0, "a finished batch leaves no journal");
}

#[test]
fn a_stale_plan_or_a_failure_changes_nothing() {
    let t = TempDir::new("renstale");
    t.file("one", b"1");
    t.file("two", b"2");
    let e = apply(t.path(), &[(raw("gone"), raw("x"))], None).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration);
    t.file("three", b"3");
    let e = apply(t.path(), &[(raw("one"), raw("uno")), (raw("two"), raw("three"))], None).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration, "a target that appeared meanwhile");
    assert!(t.path().join("one").exists() && t.path().join("two").exists() && !t.path().join("uno").exists());
    // An existing target that is not part of the batch is refused before anything moves.
    std::fs::create_dir(t.path().join("blocker")).unwrap();
    let e = apply(t.path(), &[(raw("one"), raw("blocker"))], None).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleGeneration);
    assert_eq!(std::fs::read(t.path().join("one")).unwrap(), b"1");
}

#[test]
#[ignore = "runs as a child process (see crash_mid_rename_restores_names)"]
fn crash_child() {
    let dir = std::path::PathBuf::from(std::env::var("FC_REN_DIR").unwrap());
    let _ = apply(&dir, &[(raw("p"), raw("q")), (raw("r"), raw("s"))], Some(&dir.join("journal")));
}

#[test]
fn crash_mid_rename_restores_names() {
    let t = TempDir::new("rencrash");
    t.file("p", b"P");
    t.file("r", b"R");
    t.dir("journal");
    let exe = std::env::current_exe().unwrap();
    let status = std::process::Command::new(exe)
        .args(["--ignored", "--exact", "crash_child", "--nocapture"])
        .env("FC_REN_DIR", t.path())
        .env("FILECRAFT_CRASH_AT", "rename_phase2")
        .status()
        .unwrap();
    assert!(!status.success(), "the child crashed");
    assert!(!t.path().join("p").exists(), "p was moved aside before the crash");
    let reports = filecraft_ops::recover(&t.path().join("journal"));
    assert_eq!(reports.len(), 1);
    assert_eq!(std::fs::read(t.path().join("p")).unwrap(), b"P", "recovery puts the original names back");
    assert_eq!(std::fs::read(t.path().join("r")).unwrap(), b"R");
}
