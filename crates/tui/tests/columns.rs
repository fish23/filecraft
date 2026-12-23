//! Panel columns: a size is never cut, columns are divided by a continuous line.

mod common;

use common::Term;
use filecraft_engine::Engine;
use filecraft_frontend::{Key, Mods, fit_size};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;

#[test]
fn a_size_that_does_not_fit_is_shortened_never_cut() {
    assert_eq!(fit_size(20_459_512, 11), "20\u{2009}459\u{2009}512");
    assert_eq!(fit_size(20_459_512, 9), "20M");
    assert_eq!(fit_size(20_000_000, 5), "19M");
    assert_eq!(fit_size(1024, 5), "1\u{2009}024");
    assert_eq!(fit_size(1024, 4), "1K");
    assert_eq!(fit_size(1536, 4), "1.5K");
    assert_eq!(fit_size(1_048_575, 5), "1M");
    assert_eq!(fit_size(1_288_490_189, 5), "1.2G");
    for n in [0, 999, 10_239, 10_188_000, u64::from(u32::MAX), u64::MAX / 2, u64::MAX] {
        assert!(fit_size(n, 5).chars().count() <= 5, "{n}: {}", fit_size(n, 5));
    }
}

#[test]
fn wide_and_narrow_panels_show_a_true_size_between_lines() {
    let t = TempDir::new("tui-columns");
    fixture(t.path());
    std::fs::File::create(t.path().join("a/big.bin")).expect("file").set_len(20_459_512).expect("size");
    for (width, size) in [(160, "20\u{2009}459\u{2009}512│"), (100, "20M│")] {
        let engine = Engine::new(common::context(t.path()));
        let term = Term::with(engine, t.path(), width, 30);
        let screen = term.screen();
        eprintln!("{}", screen.join("\n"));
        let row = screen.iter().find(|l| l.contains("big.bin")).expect("row");
        assert!(row.contains(size), "{width}: {row}");
        let header = screen.iter().find(|l| l.contains("Name")).expect("header");
        assert!(header.contains("│Date") || header.contains("Size│"), "{header}");
    }
}

#[test]
fn ctrl_space_measures_a_directory_and_an_archive() {
    let t = TempDir::new("tui-measure");
    fixture(t.path());
    std::fs::create_dir_all(t.path().join("a/sub/deep")).expect("dirs");
    for name in ["a/sub/one.bin", "a/sub/deep/two.bin"] {
        std::fs::File::create(t.path().join(name)).expect("file").set_len(10_000_000).expect("size");
    }
    // Ten thousand zeros in a ZIP: much smaller on disk than unpacked.
    let zipped = std::process::Command::new("python3")
        .args(["-I", "-c", "import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1],'w',8)\nz.writestr('d/e/big.txt','0'*10000)\nz.close()"])
        .arg(t.path().join("a/pack.zip"))
        .status()
        .expect("python3");
    assert!(zipped.success());
    let mut term = Term::new(t.path());

    let go = |term: &mut Term, name: &str| {
        term.key(Mods::NONE, Key::Home);
        for _ in 0..20 {
            if term.tui.cursor_entry().is_some_and(|e| e.name.display_lossy() == name) {
                return;
            }
            term.key(Mods::NONE, Key::Down);
        }
        panic!("{name} not listed");
    };
    let wait = |term: &mut Term, text: &str| {
        for _ in 0..500 {
            term.settle();
            if term.tui.status.as_deref().is_some_and(|s| s.contains(text)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{text}: {:?}", term.tui.status);
    };

    go(&mut term, "sub");
    term.key(Mods::CTRL, Key::Space);
    wait(&mut term, "sub: 20\u{2009}000\u{2009}001 B, 3 files");
    let screen = term.screen();
    assert!(screen.iter().any(|l| l.contains("/sub") && l.contains("19M│")), "{}", screen.join("\n"));
    assert!(term.tui.tab(0).selection.is_empty(), "Ctrl+Space does not select");

    go(&mut term, "pack.zip");
    term.key(Mods::CTRL, Key::Space);
    wait(&mut term, "pack.zip: 10\u{2009}000 B unpacked, 1 files");
}
