//! FC.10 step 3 in the terminal: Quick View in the other half, Thumbnails and the F3 viewer with
//! pictures of half blocks (FC-VIEW-01; until 2026-12-19 a note said they need the window).

mod common;

use common::Term;
use filecraft_frontend::{Action, Key, Mods, ViewMode};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-previews");
    fixture(t.path());
    (Term::new(t.path()), t)
}

/// The right half of the screen.
fn right(t: &Term) -> String {
    t.screen().iter().map(|l| l.chars().skip(50).collect::<String>()).collect::<Vec<_>>().join("\n")
}

#[test]
fn ctrl_q_draws_the_preview_in_the_other_panel() {
    let (mut t, _root) = term();
    t.key(N, Key::End);
    t.key(Mods::CTRL, Key::Char('q'));
    let r = right(&t);
    for text in ["Quick View", "readme.md", "Hello from FileCraft", "second line"] {
        assert!(r.contains(text), "{text}:\n{r}");
    }
    // The preview's panel still says where it is: that is where F5 copies to.
    assert!(t.screen()[1].chars().skip(50).collect::<String>().contains("/b"), "{}", t.screen()[1]);
    t.key(N, Key::Up);
    assert!(right(&t).contains("0123456789"), "{}", right(&t));
    t.key(Mods::CTRL, Key::Char('q'));
    assert!(!right(&t).contains("Quick View"));
}

/// A 4×4 picture (PPM): the upper half red, the lower half blue.
fn flag(root: &std::path::Path, name: &str) {
    let mut ppm = b"P6\n4 4\n255\n".to_vec();
    ppm.extend([[255u8, 0, 0]; 8].concat());
    ppm.extend([[0u8, 0, 255]; 8].concat());
    std::fs::write(root.join(name), ppm).unwrap();
}

/// Cells whose upper pixel is `up` and lower one `down`.
fn blocks(t: &Term, up: (u8, u8, u8), down: (u8, u8, u8)) -> usize {
    use ratatui::style::Color::Rgb;
    let c = |(r, g, b)| Rgb(r, g, b);
    let buf = t.term.backend().buffer();
    buf.content().iter().filter(|x| x.symbol() == "▀" && x.fg == c(up) && x.bg == c(down)).count()
}

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

/// FC-VIEW-01 in a terminal: real pictures, not a note about the graphical window.
#[test]
fn pictures_are_drawn_in_the_grid_the_quick_view_and_the_viewer() {
    let (mut t, root) = term();
    flag(&root.path().join("a"), "0flag.ppm");
    t.key(Mods::CTRL, Key::Char('r'));
    t.tui.act(Action::ViewThumbnails);
    for _ in 0..50 {
        t.settle();
    }
    assert_eq!(t.tui.view_mode[0], ViewMode::Thumbnails);
    assert!(t.shows("0flag.ppm") && t.shows("[ dir ]") && t.shows("[ txt ]"), "{}", t.screen().join("\n"));
    assert_eq!((blocks(&t, RED, RED), blocks(&t, BLUE, BLUE)), (4, 4), "{}", t.screen().join("\n"));
    // Down goes by a row of the grid, a click on a picture moves the cursor.
    assert!(t.tui.grid_columns[0] >= 2);
    t.click("0flag.ppm");
    assert_eq!(t.tui.tab(0).cursor.as_ref().unwrap().display_lossy(), "0flag.ppm");

    t.key(N, Key::F(3));
    t.tui.wait_picture(std::time::Duration::from_secs(5));
    t.draw();
    assert!(t.shows("0flag.ppm · 4×4") && !t.shows("[ dir ]"));
    assert_eq!((blocks(&t, RED, RED), blocks(&t, BLUE, BLUE)), (4, 4));
    t.key(N, Key::F(4));
    t.tui.wait_viewer(std::time::Duration::from_secs(5));
    t.draw();
    assert!(t.tui.picture.is_none() && t.shows("P6"), "F4: the bytes");
    t.key(N, Key::Escape);

    t.tui.act(Action::ViewFull);
    t.key(Mods::CTRL, Key::Char('q'));
    for _ in 0..50 {
        t.settle();
    }
    assert!(right(&t).contains("Quick View") && right(&t).contains("0flag.ppm"));
    assert_eq!(blocks(&t, RED, RED), 4);
    // Safe mode: no picture is decoded.
    t.tui.previews = false;
    t.key(Mods::CTRL, Key::Char('q'));
    t.key(N, Key::F(3));
    assert!(t.tui.picture.is_none() && t.tui.viewer.is_some());
}

#[test]
fn a_large_picture_is_fitted_and_a_damaged_one_says_so() {
    let (mut t, root) = term();
    let mut ppm = b"P6\n1000 500\n255\n".to_vec();
    ppm.extend(std::iter::repeat_n([0u8, 128, 0], 500_000).flatten());
    std::fs::write(root.path().join("a/0big.ppm"), ppm).unwrap();
    std::fs::write(root.path().join("a/0bad.png"), b"\x89PNG\r\n\x1a\nnonsense").unwrap();
    t.key(Mods::CTRL, Key::Char('r'));
    t.tui.run("cursor.set", serde_json::json!({"name": "0big.ppm"}));
    t.key(N, Key::F(3));
    t.tui.wait_picture(std::time::Duration::from_secs(10));
    t.draw();
    // 98 columns wide (the frame takes two), half as many pixel rows.
    assert_eq!(blocks(&t, (0, 128, 0), (0, 128, 0)), 98 * 24);
    t.key(N, Key::Escape);
    t.tui.run("cursor.set", serde_json::json!({"name": "0bad.png"}));
    t.key(N, Key::F(3));
    t.tui.wait_picture(std::time::Duration::from_secs(5));
    t.draw();
    assert!(t.shows("damaged"), "{}", t.screen().join("\n"));
}
