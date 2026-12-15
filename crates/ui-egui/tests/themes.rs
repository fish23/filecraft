//! FC.10 step 4b in the GUI, real egui frames: the theme list, the editor and the live palette.

use egui::{Color32, Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Dialog};
use filecraft_testkit::TempDir;
use filecraft_ui_egui::{App, ModePref};

struct Gui {
    app: App,
    ctx: egui::Context,
    _t: TempDir,
}

impl Gui {
    fn new() -> Gui {
        let t = TempDir::new("gui-themes");
        t.file("a/x", b"x");
        t.dir("b");
        let mut app = App::new(Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config"))));
        app.open(&t.path().join("a"), &t.path().join("b"));
        app.set_mode(ModePref::Dark);
        // The list and editor are tested from FileCraft's theme (the default is NC, D-40).
        app.set_theme("filecraft");
        Gui { app, ctx: egui::Context::default(), _t: t }
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                texts.push(t.galley.text().to_owned());
            }
        }
        texts
    }

    /// A modal needs a second frame to take its size.
    fn settle(&mut self) -> Vec<String> {
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    fn key(&mut self, key: Key) -> Vec<String> {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        self.settle()
    }

    fn letter(&mut self, key: Key, c: &str) -> Vec<String> {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text(c.to_owned())]);
        self.settle()
    }
}

fn has(texts: &[String], needle: &str) -> bool {
    texts.iter().any(|t| t.contains(needle))
}

#[test]
fn the_theme_list_previews_live_and_the_editor_changes_the_palette() {
    let mut g = Gui::new();
    g.settle();
    g.app.act(Action::Themes);
    let texts = g.settle();
    for needle in ["Themes", "FileCraft", "Norton Commander", "High Contrast", "Nord", "Clone (C)", "Edit (E)", "Import (I)", "Export (X)"] {
        assert!(has(&texts, needle), "{needle}: {texts:?}");
    }
    g.key(Key::ArrowDown);
    assert_eq!(g.app.palette().panel, Color32::from_rgb(0, 0, 0xaa), "previewed");
    let texts = g.letter(Key::E, "e");
    for needle in ["Edit theme", "Window background", "Cursor row", "Folder names", "radius", "font_size"] {
        assert!(has(&texts, needle), "{needle}: {texts:?}");
    }
    let row = match &g.app.dialog {
        Some(Dialog::ThemeEdit { rows, .. }) => rows.iter().position(|r| r.token == "surface.panel").unwrap(),
        other => panic!("{other:?}"),
    };
    g.app.theme_set(row, "#102030");
    g.settle();
    assert_eq!(g.app.palette().panel, Color32::from_rgb(0x10, 0x20, 0x30));
    // The light set is shown while it is edited, whatever the appearance.
    g.key(Key::Tab);
    assert!(!g.app.palette().dark);
    // Norton Commander's light set is its blue too (D-40); the dark edit is not shown.
    assert_eq!(g.app.palette().panel, Color32::from_rgb(0, 0, 0xaa));
    g.key(Key::Escape);
    assert!(g.app.palette().dark);
    g.key(Key::Escape);
    assert_eq!(g.app.palette().panel, Color32::from_rgb(0x15, 0x19, 0x23), "the saved theme again");
}

#[test]
fn the_theme_sets_corner_radius_and_text_size() {
    let mut g = Gui::new();
    g.settle();
    g.app.set_theme("classic-commander");
    g.settle();
    let style = g.ctx.global_style();
    assert_eq!(style.visuals.window_corner_radius.nw, 0);
    assert_eq!(style.text_styles[&egui::TextStyle::Body].family, egui::FontFamily::Monospace);
    g.app.set_theme("high-contrast");
    g.settle();
    assert_eq!(g.ctx.global_style().text_styles[&egui::TextStyle::Body].size, 16.0);
}

/// D-40: without any choice the window shows Norton Commander: blue panels, cyan cursor row with
/// black text, yellow marks.
#[test]
fn the_default_look_is_norton_commander_d40() {
    let t = TempDir::new("gui-nc");
    t.file("a/x", b"x");
    t.dir("b");
    let mut app = App::new(Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config"))));
    app.open(&t.path().join("a"), &t.path().join("b"));
    let mut g = Gui { app, ctx: egui::Context::default(), _t: t };
    for mode in [ModePref::Dark, ModePref::Light] {
        g.app.set_mode(mode);
        g.frame(Vec::new());
        let p = g.app.palette();
        assert_eq!(p.panel, Color32::from_rgb(0, 0, 0xaa), "{mode:?}: NC blue");
        assert_eq!(p.selected, Color32::from_rgb(0, 0xaa, 0xaa), "{mode:?}: the cursor row");
        assert_eq!(p.selected_text, Color32::BLACK, "{mode:?}: black on cyan");
        assert_eq!(p.text_marked, Color32::from_rgb(0xff, 0xff, 0x55), "{mode:?}: marks");
    }
}
