//! FC.10 step 4c in the terminal: the toolbar row, the context menu and clickable breadcrumbs.

mod common;

use common::Term;
use filecraft_frontend::{Action, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use filecraft_tui::crossterm::event::{MouseButton, MouseEventKind};

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-ux");
    fixture(t.path());
    let engine = filecraft_engine::Engine::new(common::context(t.path()).with_config_dir(t.path().join("config")));
    (Term::with(engine, t.path(), 100, 30), t)
}

#[test]
fn chosen_toolbar_buttons_are_drawn_and_clickable() {
    let (mut t, _root) = term();
    assert!(!t.screen()[1].contains("New directory"));
    t.tui.cmd("toolbar.configure", serde_json::json!({"items": ["mkdir", "refresh"]})).unwrap();
    t.draw();
    assert!(t.screen()[1].contains("New directory") && t.screen()[1].contains("Refresh"), "{}", t.screen()[1]);
    t.click("New directory");
    assert!(t.shows("Enter OK"), "{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.tui.act(Action::Toolbar);
    t.draw();
    for text in ["Toolbar", "[x] New directory", "[x] Refresh", "[ ] ", "Space show/hide"] {
        assert!(t.shows(text), "{text}:\n{}", t.screen().join("\n"));
    }
}

#[test]
fn shift_f10_draws_the_context_menu() {
    let (mut t, _root) = term();
    t.key(N, Key::End);
    t.key(Mods::SHIFT, Key::F(10));
    for text in ["readme.md", "Open", "Copy…", "Move to trash…"] {
        assert!(t.shows(text), "{text}:\n{}", t.screen().join("\n"));
    }
    t.key(N, Key::Escape);
}

#[test]
fn a_click_on_a_part_of_the_path_goes_there() {
    let (mut t, root) = term();
    // Into the directory `sub`, then back up by clicking its parent in the title.
    t.key(N, Key::Down);
    t.key(N, Key::Enter);
    let title = t.screen()[1].clone();
    assert!(title.contains("/a/sub"), "{title}");
    let (x, y) = t.find("a/sub").unwrap();
    t.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    let here = t.tui.engine().display_location(t.tui.tab(0).location.as_ref().unwrap());
    assert_eq!(here, root.path().join("a").display().to_string());
}
