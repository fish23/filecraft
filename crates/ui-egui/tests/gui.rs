//! FC.04 GUI interaction tests: real egui frames driven by synthetic keyboard input, over a
//! real desktop engine (background listing, operation queue, journal, trash). No display needed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Color32, Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use filecraft_ui_egui::{App, Dialog, ViewMode};

struct Gui {
    app: App,
    ctx: egui::Context,
    t: TempDir,
}

impl Gui {
    /// Left panel: `a/` with files and a dir; right panel: empty `b/`.
    fn new() -> Gui {
        let t = TempDir::new("gui");
        t.file("a/alpha.txt", b"alpha\n");
        t.file("a/beta.log", b"0123456789");
        t.file("a/readme.md", b"Hello from FileCraft\nsecond line\n");
        t.file("a/sub/inner.txt", b"x");
        t.dir("b");
        t.dir("trash");
        t.dir("journal");
        let ctx = Context::desktop().with_trash_dir(t.path().join("trash")).with_journal_dir(t.path().join("journal"));
        let mut app = App::new(Engine::new(ctx));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), t };
        g.settle();
        g
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.t.path().join(rel)
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        // Tessellate like the host does, then drop the texture changes on purpose.
        let _ = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
    }

    /// Every text drawn in one frame.
    fn texts(&mut self) -> Vec<String> {
        let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        self.settle();
    }

    fn key(&mut self, key: Key) {
        self.key_with(Modifiers::NONE, key);
    }

    fn text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_owned())]);
        self.settle();
    }

    /// Pumps until listings and operations are idle (bounded), drawing a frame each time.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            let s = self.app.engine().session();
            let listing = s.panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some()));
            if !listing && !self.app.busy() || self.app.pending_decision().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle: {:?}", self.app.operations);
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new());
    }

    fn side(&self) -> usize {
        self.app.engine().session().active.index()
    }

    fn tab(&self, side: usize) -> &filecraft_engine::Tab {
        let p = &self.app.engine().session().panels[side];
        &p.tabs[p.active_tab]
    }

    fn cursor(&self) -> String {
        self.tab(self.side()).cursor.as_ref().map(|c| c.display_lossy()).unwrap_or_default()
    }

    fn location(&self, side: usize) -> PathBuf {
        PathBuf::from(self.tab(side).location.as_ref().map(filecraft_model::Location::display).unwrap_or_default())
    }

    fn goto_cursor(&mut self, name: &str) {
        self.key(Key::Home);
        for _ in 0..20 {
            if self.cursor() == name {
                return;
            }
            self.key(Key::ArrowDown);
        }
        panic!("{name} not found, cursor at {}", self.cursor());
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn cursor_starts_on_first_entry_and_arrows_move_it() {
    let mut g = Gui::new();
    assert_eq!(g.cursor(), "..", "the cursor starts on the `..` row like TC");
    g.key(Key::ArrowDown);
    assert_eq!(g.cursor(), "sub", "directories first");
    g.key(Key::ArrowDown);
    assert_eq!(g.cursor(), "alpha.txt");
    g.key(Key::End);
    assert_eq!(g.cursor(), "readme.md");
    g.key(Key::Home);
    assert_eq!(g.cursor(), "..");
}

#[test]
fn enter_on_the_parent_row_goes_up_and_it_is_never_selected_or_acted_on() {
    let mut g = Gui::new();
    g.goto_cursor("sub");
    g.key(Key::Enter);
    assert_eq!(g.location(0), g.p("a/sub"));
    assert_eq!(g.cursor(), "..");
    g.key(Key::Insert);
    assert!(g.tab(0).selection.is_empty(), "Insert on `..` selects nothing");
    assert_eq!(g.cursor(), "inner.txt", "and still advances");
    g.key(Key::Home);
    for k in [Key::F5, Key::F6, Key::F8] {
        g.key(k);
        assert!(g.app.dialog.is_none(), "{k:?} on `..` opens no dialog");
    }
    g.key_with(Modifiers::SHIFT, Key::F6);
    assert!(g.app.dialog.is_none(), "`..` cannot be renamed");
    g.key(Key::Enter);
    assert_eq!(g.location(0), g.p("a"), "Enter on `..` goes up");
    assert_eq!(g.cursor(), "sub", "with the cursor on the directory we came from");
}

#[test]
fn enter_opens_directory_and_backspace_returns_with_cursor_on_it() {
    let mut g = Gui::new();
    g.goto_cursor("sub");
    g.key(Key::Enter);
    assert_eq!(g.location(0), g.p("a/sub"));
    assert_eq!(g.cursor(), "..", "a new directory opens with the cursor on `..`");
    g.key(Key::Backspace);
    assert_eq!(g.location(0), g.p("a"));
    assert_eq!(g.cursor(), "sub", "back in the parent the cursor stays on the directory we came from");
    g.key_with(Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(g.location(0), g.p("a/sub"), "Alt+Left goes back in history");
}

#[test]
fn tab_switches_panels_and_ctrl_u_swaps_them() {
    let mut g = Gui::new();
    assert_eq!(g.side(), 0);
    g.key(Key::Tab);
    assert_eq!(g.side(), 1);
    g.key_with(Modifiers::COMMAND, Key::U);
    assert_eq!(g.location(0), g.p("b"));
    assert_eq!(g.location(1), g.p("a"));
}

#[test]
fn quick_search_jumps_by_typed_prefix_and_escape_ends_it() {
    let mut g = Gui::new();
    g.text("re");
    assert_eq!(g.cursor(), "readme.md");
    assert_eq!(g.app.quick.as_deref(), Some("re"));
    g.key(Key::Backspace);
    assert_eq!(g.app.quick.as_deref(), Some("r"));
    g.key(Key::Escape);
    assert_eq!(g.app.quick, None);
    g.text("B");
    assert_eq!(g.cursor(), "beta.log", "case-insensitive");
}

#[test]
fn insert_selects_and_advances_minus_and_plus_by_mask_ctrl_a_all() {
    let mut g = Gui::new();
    g.goto_cursor("alpha.txt");
    g.key(Key::Insert);
    assert_eq!(g.cursor(), "beta.log");
    g.key(Key::Insert);
    assert_eq!(g.tab(0).selection.len(), 2);
    // D-43: - and + open the mask dialog; empty = * (files only).
    g.key(Key::Minus);
    g.key(Key::Enter);
    assert!(g.tab(0).selection.is_empty());
    g.key(Key::Plus);
    g.text("*.txt");
    g.key(Key::Enter);
    assert_eq!(g.tab(0).selection.len(), 1, "alpha.txt");
    g.key_with(Modifiers::COMMAND, Key::A);
    assert_eq!(g.tab(0).selection.len(), 4, "Ctrl+A: files and the directory");
}

#[test]
fn sort_and_view_mode_keys() {
    let mut g = Gui::new();
    g.key_with(Modifiers::COMMAND, Key::F6);
    assert_eq!(g.tab(0).sort.key.as_str(), "size");
    g.key_with(Modifiers::COMMAND, Key::F6);
    assert!(g.tab(0).sort.descending, "the same sort key again reverses the order");
    g.key_with(Modifiers::COMMAND, Key::F1);
    assert_eq!(g.app.view_mode[0], ViewMode::Brief);
    g.key_with(Modifiers::COMMAND, Key::F2);
    assert_eq!(g.app.view_mode[0], ViewMode::Full);
}

#[test]
fn f5_copies_selection_to_the_other_panel() {
    let mut g = Gui::new();
    g.goto_cursor("alpha.txt");
    g.key(Key::Insert);
    g.key(Key::Insert); // alpha.txt + beta.log
    g.key(Key::F5);
    match &g.app.dialog {
        Some(Dialog::Transfer { moving: false, dest, .. }) => assert_eq!(Path::new(dest), g.p("b")),
        other => panic!("expected the copy dialog, got {other:?}"),
    }
    g.key(Key::Enter);
    assert_eq!(read(&g.p("b/alpha.txt")), "alpha\n");
    assert_eq!(read(&g.p("b/beta.log")), "0123456789");
    assert!(g.p("a/alpha.txt").exists(), "copy keeps the source");
    assert!(g.tab(0).selection.is_empty(), "selection cleared after the batch");
    assert_eq!(g.app.operations.last().unwrap()["state"], "completed");
}

#[test]
fn f6_moves_and_escape_cancels_a_dialog() {
    let mut g = Gui::new();
    g.goto_cursor("beta.log");
    g.key(Key::F6);
    g.key(Key::Escape);
    assert!(g.app.dialog.is_none());
    assert!(g.p("a/beta.log").exists(), "cancelled dialog does nothing");
    g.key(Key::F6);
    g.key(Key::Enter);
    assert!(!g.p("a/beta.log").exists());
    assert_eq!(read(&g.p("b/beta.log")), "0123456789");
}

#[test]
fn collision_dialog_answers_from_the_keyboard() {
    let mut g = Gui::new();
    std::fs::write(g.p("b/alpha.txt"), "old").unwrap();
    g.goto_cursor("alpha.txt");
    g.key(Key::F5);
    g.key(Key::Enter);
    let op = g.app.pending_decision().expect("collision asks the user");
    let options: Vec<String> = op["decision"]["options"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect();
    let skip = options.iter().position(|o| o == "skip").expect("skip offered");
    g.key([Key::Num1, Key::Num2, Key::Num3, Key::Num4][skip]);
    assert_eq!(read(&g.p("b/alpha.txt")), "old", "skip keeps the target");
    g.goto_cursor("alpha.txt");
    g.key(Key::F5);
    g.key(Key::Enter);
    let over = options.iter().position(|o| o == "overwrite").expect("overwrite offered");
    g.key([Key::Num1, Key::Num2, Key::Num3, Key::Num4][over]);
    assert_eq!(read(&g.p("b/alpha.txt")), "alpha\n");
}

#[test]
fn f7_makes_a_directory_from_typed_name() {
    let mut g = Gui::new();
    g.key(Key::F7);
    assert!(matches!(g.app.dialog, Some(Dialog::Mkdir { .. })));
    g.frame(Vec::new()); // the text field takes focus
    g.text("new dir");
    g.key(Key::Enter);
    assert!(g.p("a/new dir").is_dir());
}

#[test]
fn f8_trashes_and_shift_f8_deletes_after_confirmation() {
    let mut g = Gui::new();
    g.goto_cursor("alpha.txt");
    g.key(Key::F8);
    assert!(matches!(g.app.dialog, Some(Dialog::Remove { permanent: false, .. })));
    g.key(Key::Enter);
    assert!(!g.p("a/alpha.txt").exists());
    assert!(g.p("trash/files/alpha.txt").exists(), "F8 goes to the XDG trash");
    g.goto_cursor("beta.log");
    g.key_with(Modifiers::SHIFT, Key::F8);
    assert!(matches!(g.app.dialog, Some(Dialog::Remove { permanent: true, .. })));
    g.key(Key::Enter);
    assert!(!g.p("a/beta.log").exists());
    assert!(!g.p("trash/files/beta.log").exists());
}

#[test]
fn f3_views_text_and_escape_closes() {
    let mut g = Gui::new();
    g.goto_cursor("readme.md");
    g.key(Key::F3);
    g.app.wait_viewer(Duration::from_secs(5));
    g.frame(Vec::new());
    let v = g.app.viewer.as_ref().expect("viewer open");
    // FC-VWR-01: the viewer shows rows of a window of the file (was: all lines, up to 16 MiB).
    assert_eq!(v.rows(20), vec!["Hello from FileCraft", "second line"]);
    assert!(!v.hex(), "text opens as text");
    g.key(Key::Escape);
    assert!(g.app.viewer.is_none());
}

/// D-42 a: the viewer fills the 1200 px window: rows are cut to the columns that fit, Right
/// scrolls sideways, F2 wraps the long line at that width.
#[test]
fn f3_viewer_fills_the_window_scrolls_sideways_and_wraps() {
    let mut g = Gui::new();
    let long: String = (0..400).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    std::fs::write(g.p("a/wide.txt"), format!("{long}\nend\n")).unwrap();
    g.app.cmd("nav.refresh", serde_json::json!({})).unwrap();
    g.settle();
    g.goto_cursor("wide.txt");
    g.key(Key::F3);
    g.app.wait_viewer(Duration::from_secs(5));
    g.frame(Vec::new());
    let width = g.app.viewer.as_ref().unwrap().width();
    assert!((100..200).contains(&width), "about 1200 px of monospace: {width} columns");
    let first = g.app.viewer.as_ref().unwrap().rows(1)[0].clone();
    assert_eq!(first.chars().count(), width);
    assert!(g.texts().iter().any(|t| t == &first), "the cut row is drawn");
    g.key(Key::ArrowRight);
    assert_eq!(g.app.viewer.as_ref().unwrap().left(), 8);
    g.key(Key::F2);
    g.frame(Vec::new());
    let v = g.app.viewer.as_ref().unwrap();
    assert!(v.wrap());
    assert_eq!(v.rows(10).len(), 400usize.div_ceil(width) + 1, "the long line in pieces of the width, then `end`");
    g.key(Key::Escape);
    assert!(g.app.viewer.is_none());
}

/// The textured rectangles drawn in one frame (pictures), as sizes.
fn picture_sizes(g: &mut Gui) -> Vec<egui::Vec2> {
    let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
    let app = &mut g.app;
    let mut out = g.ctx.run_ui(raw, |ui| app.ui(ui));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                let r = m.vertices.iter().fold(egui::Rect::NOTHING, |r, v| r.union(egui::Rect::from_min_max(v.pos, v.pos)));
                Some(r.size())
            }
            _ => None,
        })
        .collect()
}

/// D-42 c: F3 on a picture: a large one fitted into the window, a small one at 100 %.
#[test]
fn f3_on_a_picture_fits_large_ones_and_shows_small_ones_at_100_percent() {
    let mut g = Gui::new();
    std::fs::write(g.p("a/big.jpg"), include_bytes!("../../thumbs/tests/data/large.jpg")).unwrap();
    std::fs::write(g.p("a/tiny.gif"), include_bytes!("../../thumbs/tests/data/anim.gif")).unwrap();
    g.app.cmd("nav.refresh", serde_json::json!({})).unwrap();
    g.settle();
    g.goto_cursor("big.jpg");
    g.key(Key::F3);
    g.app.wait_picture(Duration::from_secs(10));
    assert!(g.app.viewer.is_none() && g.app.picture.is_some());
    let sizes = picture_sizes(&mut g);
    let big = sizes.iter().find(|s| s.x > 100.0).copied().unwrap_or_else(|| panic!("the picture is drawn: {sizes:?}"));
    assert!(big.x < 1200.0 && big.y < 800.0, "1600×1200 fitted into the window: {big:?}");
    assert!((big.x / big.y - 4.0 / 3.0).abs() < 0.01, "aspect kept: {big:?}");
    g.key(Key::Escape);
    assert!(g.app.picture.is_none());
    g.goto_cursor("tiny.gif");
    g.key(Key::F3);
    g.app.wait_picture(Duration::from_secs(10));
    let sizes = picture_sizes(&mut g);
    assert!(sizes.iter().any(|s| (s.x - 4.0).abs() < 0.01 && (s.y - 2.0).abs() < 0.01), "4×2 at 100 %: {sizes:?}");
    g.key(Key::Escape);
}

#[test]
fn ctrl_t_opens_a_tab_and_ctrl_w_closes_it() {
    let mut g = Gui::new();
    g.key_with(Modifiers::COMMAND, Key::T);
    assert_eq!(g.app.engine().session().panels[0].tabs.len(), 2);
    assert_eq!(g.location(0), g.p("a"), "the new tab starts where we were");
    let active = g.app.engine().session().panels[0].active_tab;
    g.key_with(Modifiers::COMMAND, Key::Tab);
    assert_ne!(g.app.engine().session().panels[0].active_tab, active, "Ctrl+Tab cycles tabs");
    g.key_with(Modifiers::COMMAND, Key::W);
    assert_eq!(g.app.engine().session().panels[0].tabs.len(), 1);
    g.key_with(Modifiers::COMMAND, Key::W);
    assert_eq!(g.app.engine().session().panels[0].tabs.len(), 1, "the last tab stays");
}

#[test]
fn f10_requests_quit() {
    let mut g = Gui::new();
    g.key(Key::F10);
    assert!(g.app.quit_requested);
}

#[test]
fn formatting_helpers() {
    assert_eq!(filecraft_ui_egui::app::format_size(1234567), "1\u{2009}234\u{2009}567");
    assert_eq!(filecraft_ui_egui::app::format_size(12), "12");
    assert_eq!(filecraft_ui_egui::app::format_time(0), "1970-01-01 00:00");
    assert_eq!(filecraft_ui_egui::app::format_time(1_765_324_800_000_000_000), "2025-12-10 00:00");
    assert_eq!(filecraft_ui_egui::app::format_time(-1_000_000_000), "1969-12-31 23:59");
    let cet = filecraft_platform::TimeZone::from_posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
    assert_eq!(filecraft_ui_egui::app::format_time_in(1_765_324_800_000_000_000, &cet), "2025-12-10 01:00", "local time in winter");
    assert_eq!(filecraft_ui_egui::app::format_time_in(1_782_907_200_000_000_000, &cet), "2026-07-01 14:00", "and in summer");
}

#[test]
fn panel_dates_use_the_apps_time_zone() {
    let mut g = Gui::new();
    assert_eq!(g.app.time_zone(), &filecraft_platform::local_time_zone(), "the app starts with the local zone");
    let when = std::time::UNIX_EPOCH + Duration::from_secs(1_765_324_800); // 2025-12-10 00:00 UTC
    std::fs::File::options().write(true).open(g.p("a/alpha.txt")).unwrap().set_modified(when).unwrap();
    g.key_with(Modifiers::COMMAND, Key::R);
    g.app.set_time_zone(filecraft_platform::TimeZone::utc());
    assert!(g.texts().iter().any(|t| t == "2025-12-10 00:00"), "UTC date drawn");
    g.app.set_time_zone(filecraft_platform::TimeZone::from_posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap());
    let texts = g.texts();
    assert!(texts.iter().any(|t| t == "2025-12-10 01:00"), "local date drawn: {texts:?}");
    assert!(!texts.iter().any(|t| t == "2025-12-10 00:00"));
    assert!(texts.iter().any(|t| t == "Date"), "the header no longer says UTC");
}

#[test]
fn appearance_switches_between_dark_and_light_and_themes_apply() {
    let mut g = Gui::new();
    // FileCraft's theme has distinct light and dark sets (NC, the default, has one, D-40).
    g.app.set_theme("filecraft");
    g.app.set_mode(filecraft_ui_egui::ModePref::Dark);
    g.frame(Vec::new());
    assert!(g.ctx.global_style().visuals.dark_mode);
    let dark_panel = g.app.palette().panel;
    g.app.set_mode(filecraft_ui_egui::ModePref::Light);
    g.frame(Vec::new());
    assert!(!g.ctx.global_style().visuals.dark_mode, "light mode reaches egui's widgets");
    assert_ne!(g.app.palette().panel, dark_panel);
    g.app.set_theme("craft.adwaita");
    g.frame(Vec::new());
    assert_eq!(g.app.palette().panel, Color32::WHITE, "Adwaita light panel");
    g.app.set_theme("craft.nord");
    g.frame(Vec::new());
    assert!(!g.app.palette().dark, "a dark-only theme in light mode falls back to FileCraft's light palette");
    g.key(Key::ArrowDown);
    assert_eq!(g.cursor(), "sub", "keys still work after restyling");
}

#[test]
fn inter_and_hack_cover_czech_and_the_ui_symbols() {
    // FC-ARC-06: the bundled faces cover Czech and every character the UI draws.
    let mut g = Gui::new();
    g.frame(Vec::new());
    let czech = "Příliš žluťoučký kůň úpěl ďábelské ódy. PŘÍLIŠ ŽLUŤOUČKÝ KŮŇ ÚPĚL ĎÁBELSKÉ ÓDY. ěščřžýáíéůúťďňó";
    let ui = "<DIR> … – \u{2009}0123456789 [/]";
    for (font, what) in [
        (egui::FontId::proportional(14.5), "Inter"),
        (egui::FontId::new(14.0, egui::FontFamily::Name("strong".into())), "Inter SemiBold"),
        (egui::FontId::monospace(13.5), "Hack"),
    ] {
        g.ctx.fonts_mut(|f| {
            assert!(f.has_glyphs(&font, czech), "{what} misses Czech glyphs");
            assert!(f.has_glyphs(&font, ui), "{what} misses UI glyphs");
        });
    }
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = fc_zip::Writer::new();
    for (n, d) in entries {
        w.add(n, d, fc_zip::Compression::Deflated).unwrap();
    }
    w.finish().unwrap()
}

#[test]
fn enter_opens_a_zip_f3_views_inside_f5_copies_out_and_writes_are_refused() {
    let mut g = Gui::new();
    std::fs::write(g.p("a/pack.zip"), zip(&[("docs/note.txt", b"from the archive\n"), ("top.txt", b"t")])).unwrap();
    g.key_with(Modifiers::COMMAND, Key::R);
    g.goto_cursor("pack.zip");
    g.key(Key::Enter);
    assert!(g.app.engine().session().panels[0].tabs[0].location.as_ref().is_some_and(|l| matches!(l, filecraft_model::Location::Archive { .. })));
    assert_eq!(g.cursor(), "..");
    g.goto_cursor("docs");
    g.key(Key::Enter);
    g.goto_cursor("note.txt");
    g.key(Key::F3);
    g.app.wait_viewer(Duration::from_secs(5));
    g.frame(Vec::new());
    assert_eq!(g.app.viewer.as_ref().expect("viewer").rows(20), vec!["from the archive"]);
    g.key(Key::Escape);
    g.key(Key::F5);
    g.key(Key::Enter);
    assert_eq!(read(&g.p("b/note.txt")), "from the archive\n", "F5 copies out of the archive");
    g.key(Key::F8);
    g.key(Key::Enter);
    assert!(g.app.status.as_deref().is_some_and(|s| s.contains("read-only")), "status: {:?}", g.app.status);
    g.key(Key::Backspace);
    g.key(Key::Backspace);
    assert_eq!(g.location(0), g.p("a"));
    assert_eq!(g.cursor(), "pack.zip", "leaving the archive puts the cursor on it");
}

#[test]
fn alt_f5_packs_alt_f9_unpacks_and_zip_writing_needs_the_warning() {
    let mut g = Gui::new();
    g.goto_cursor("sub");
    g.key_with(Modifiers::ALT, Key::F5);
    match &g.app.dialog {
        Some(Dialog::Pack { name, zip: true }) => assert_eq!(name, "sub.zip"),
        other => panic!("expected the pack dialog, got {other:?}"),
    }
    g.key(Key::Enter);
    assert!(g.p("b/sub.zip").is_file(), "packed into the other panel");
    // Unpack it from the right panel back into the left one, into a subdirectory.
    g.key(Key::Tab);
    g.key_with(Modifiers::COMMAND, Key::R);
    g.goto_cursor("sub.zip");
    g.key_with(Modifiers::ALT, Key::F9);
    let here = g.p("b").to_string_lossy().into_owned();
    let other = g.p("a");
    match g.app.dialog.as_mut() {
        Some(Dialog::Unpack { subdir, dest }) => {
            assert_eq!(Path::new(dest.as_str()), other, "the other panel is offered");
            *dest = here;
            *subdir = true;
        }
        other => panic!("expected the unpack dialog, got {other:?}"),
    }
    g.key(Key::Enter);
    assert_eq!(read(&g.p("b/sub/sub/inner.txt")), "x", "into `sub/` named after the archive");
    // Writing into the ZIP: refused until switched on, after a warning.
    g.key(Key::Enter); // into sub.zip
    assert_eq!(g.cursor(), "..");
    g.key(Key::Tab);
    g.goto_cursor("alpha.txt");
    g.key(Key::F5);
    g.key(Key::Enter);
    assert!(g.app.status.as_deref().is_some_and(|s| s.contains("switched off")), "{:?}", g.app.status);
    assert!(!g.app.engine().zip_write());
    g.app.dialog = Some(Dialog::ZipWrite);
    g.key(Key::Enter);
    assert!(g.app.engine().zip_write(), "confirmed in the warning dialog");
    g.key(Key::F5);
    g.key(Key::Enter);
    let names: Vec<String> = g.tab(1).entries.iter().map(|e| e.name.display_lossy()).collect();
    assert!(names.contains(&"alpha.txt".to_owned()), "copied into the ZIP: {names:?}");
}

#[test]
fn ctrl_d_hotlist_adds_and_opens_saved_directories() {
    let mut g = Gui::new();
    g.key_with(Modifiers::COMMAND, Key::D);
    assert_eq!(g.app.dialog, Some(Dialog::Hotlist));
    g.key(Key::A);
    assert_eq!(g.app.bookmarks().len(), 1, "A adds the current directory");
    g.key(Key::Escape);
    assert!(g.app.dialog.is_none());
    g.goto_cursor("sub");
    g.key(Key::Enter);
    assert_eq!(g.location(0), g.p("a/sub"));
    g.key_with(Modifiers::COMMAND, Key::D);
    g.key(Key::Num1);
    assert!(g.app.dialog.is_none(), "opening closes the hotlist");
    assert_eq!(g.location(0), g.p("a"));
}

#[test]
fn ctrl_m_multi_rename_previews_starts_and_undoes() {
    let mut g = Gui::new();
    g.goto_cursor("alpha.txt");
    g.key(Key::Insert);
    g.key(Key::Insert); // alpha.txt + beta.log
    g.key_with(Modifiers::COMMAND, Key::M);
    let m = g.app.multi_rename.as_mut().expect("the tool opens");
    assert_eq!((m.name_mask.as_str(), m.ext_mask.as_str(), m.regex), ("[N]", "[E]", false), "TC defaults; RegEx off");
    m.name_mask = "file_[C]".into();
    m.counter_digits = 2;
    g.frame(Vec::new());
    let rows = &g.app.multi_rename.as_ref().unwrap().rows;
    assert_eq!(rows[0]["new"], "file_01.txt", "{rows:?}");
    assert_eq!(rows[1]["new"], "file_02.log");
    assert!(g.p("a/alpha.txt").exists(), "the preview touches nothing");
    g.app.rename_start();
    g.settle();
    assert!(g.p("a/file_01.txt").exists() && g.p("a/file_02.log").exists());
    g.frame(Vec::new());
    assert_eq!(g.app.multi_rename.as_ref().unwrap().rows[0]["old"], "file_01.txt", "the tool follows the new names");
    g.app.rename_undo();
    g.settle();
    assert!(g.p("a/alpha.txt").exists() && g.p("a/beta.log").exists(), "Undo");
    g.key(Key::Escape);
    assert!(g.app.multi_rename.is_none());
}

/// Renders the Multi-Rename tool with the CPU renderer to `FC_SHOT` (PPM), for documentation.
#[test]
#[ignore = "writes a screenshot; run by hand"]
fn screenshot_multi_rename() {
    let Some(out) = std::env::var_os("FC_SHOT") else { return };
    let t = TempDir::new("shot");
    for n in [
        "vac-sick-leave request form 03-10-08.xls",
        "vac-sick-leave request form 05-30-07.xls",
        "vac-sick-leave request form 10-16-07.xls",
        "notes.txt",
    ] {
        t.file(format!("a/{n}"), b"x");
    }
    t.dir("b");
    let mut app = App::new(Engine::new(Context::headless_cli().with_parent_row(true)));
    app.open(&t.path().join("a"), &t.path().join("b"));
    app.set_mode(filecraft_ui_egui::ModePref::Dark);
    for n in ["vac-sick-leave request form 03-10-08.xls", "vac-sick-leave request form 05-30-07.xls", "vac-sick-leave request form 10-16-07.xls"] {
        app.cmd("selection.toggle", serde_json::json!({"name": n})).unwrap();
    }
    app.start_multi_rename();
    {
        let m = app.multi_rename.as_mut().unwrap();
        m.search = "vac".into();
        m.replace = "vacation".into();
    }
    let ctx = egui::Context::default();
    let (w, h) = (1400usize, 860usize);
    let mut sr = egui_software_backend::EguiSoftwareRender::new(egui_software_backend::ColorFieldOrder::Rgba);
    let mut pixels = vec![[0u8; 4]; w * h];
    for frame in 0..6 {
        // Time moves on so fade-in animations finish.
        let raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
            time: Some(f64::from(frame)),
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui(ui));
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        pixels.fill([0, 0, 0, 255]);
        let mut buf = egui_software_backend::BufferMutRef::new(&mut pixels, w, h);
        sr.render(&mut buf, &prims, &out.textures_delta, out.pixels_per_point);
        out.textures_delta.clear();
    }
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    for p in &pixels {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}

/// FC-VIEW-01/02: File List, Full with permissions and Custom Columns in the GUI. Both panels
/// get the same treatment, so the screen shows one mode only.
#[test]
fn file_list_full_and_custom_columns() {
    use filecraft_frontend::Action;
    let mut g = Gui::new();
    let both = |g: &mut Gui, f: &dyn Fn(&mut Gui)| {
        f(g);
        g.key(Key::Tab);
        f(g);
        g.key(Key::Tab);
    };
    let all = g.texts().join(" | ");
    assert!(all.contains("-rw-r--r--") && all.contains("Permissions"), "Full shows the permissions: {all}");
    both(&mut g, &|g| g.key_with(Modifiers::COMMAND, Key::F7));
    let all = g.texts().join(" | ");
    assert!(all.contains("alpha.txt") && !all.contains("-rw-r--r--") && !all.contains("Size"), "File List is names only: {all}");
    both(&mut g, &|g| {
        g.key_with(Modifiers::COMMAND, Key::F8);
        g.app.act(Action::ColumnPermissions);
        g.app.act(Action::ColumnSize);
    });
    let all = g.texts().join(" | ");
    assert!(all.contains("Date") && !all.contains("Size") && !all.contains("-rw-r--r--"), "Custom follows the columns: {all}");
    both(&mut g, &|g| g.key_with(Modifiers::COMMAND, Key::F2));
    let all = g.texts().join(" | ");
    assert!(all.contains("Size") && all.contains("-rw-r--r--"), "Full is the full set again: {all}");
}

/// FC-VIEW-01: Tree in the GUI shows the directories (no files); Right opens one, Down follows.
#[test]
#[cfg_attr(target_os = "macos", ignore = "the root of macOS has more directories than the window has rows; the terminal test checks the same")]
fn tree_mode_draws_directories_and_follows_the_cursor() {
    let mut g = Gui::new();
    g.key_with(Modifiers::COMMAND, Key::F9);
    let all = g.texts().join(" | ");
    assert!(!all.contains("sub") && !all.contains("alpha.txt"), "a tree of directories, location closed: {all}");
    g.key(Key::ArrowRight);
    let all = g.texts().join(" | ");
    assert!(all.contains("sub") && !all.contains("alpha.txt"), "{all}");
    g.key(Key::ArrowDown);
    assert_eq!(g.location(0), g.p("a/sub"));
}

/// FC-UX-01: an address that leads nowhere is said so in the status line and the panel stays.
#[test]
fn an_invalid_address_is_reported_and_the_panel_stays() {
    let mut g = Gui::new();
    let before = g.location(0);
    let missing = before.join("nothing here");
    let file = before.join("alpha.txt");
    for (typed, why) in [(missing.to_str().unwrap(), "no such"), (file.to_str().unwrap(), "not a directory"), ("relative/place", "absolute")] {
        g.app.status = None;
        g.key_with(Modifiers::COMMAND, Key::L);
        match g.app.dialog.as_mut() {
            Some(Dialog::GoTo { path, .. }) => *path = typed.to_owned(),
            other => panic!("expected Go to, got {other:?}"),
        }
        g.key(Key::Enter);
        assert!(g.app.dialog.is_none());
        assert_eq!(g.location(0), before, "{typed:?}");
        let status = g.app.status.clone().unwrap_or_default().to_lowercase();
        assert!(status.contains(why), "{typed:?}: {status:?}");
        assert!(g.texts().iter().any(|t| t.to_lowercase().contains(why)), "{typed:?}: it is drawn");
        assert_eq!(g.tab(0).entries.len(), 4, "{typed:?}: the listing is still there");
    }
}
