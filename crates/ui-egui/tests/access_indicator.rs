//! ADDON Access Policy, cut AP.D (FC-AP-06): AT-FC-AP-06A (permanent indicator, detail by mouse
//! and keyboard, exact data from the engine, RO/RW/DENIED, virtual paths only, resize) and
//! AT-FC-AP-06B (thousands of grants: only visible rows are laid out, the last one is reachable).
//! Real egui frames over a real desktop engine; no display needed.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use filecraft_ui_egui::{App, Dialog};

const INDICATOR: &str = "RESTRICTED SESSION ▾";

struct Gui {
    app: App,
    ctx: egui::Context,
    size: egui::Vec2,
}

fn policy(root: &Path, extra: &[String]) -> AccessPolicy {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, rest) = AccessArgs::extract(a).unwrap();
    assert!(rest.is_empty());
    AccessPolicy::resolve(&args, root, LaunchKind::Local).unwrap().unwrap()
}

impl Gui {
    fn new(root: &Path, extra: &[String], restricted: bool) -> Gui {
        let mut ctx = Context::desktop();
        if restricted {
            ctx = ctx.with_access(Arc::new(policy(root, extra)));
        }
        let mut app = App::new(Engine::new(ctx));
        app.open(root, root);
        let mut g = Gui { app, ctx: egui::Context::default(), size: egui::vec2(1200.0, 800.0) };
        g.settle();
        g
    }

    fn raw(&self, events: Vec<Event>) -> RawInput {
        RawInput { events, screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)), ..RawInput::default() }
    }

    /// One frame; returns every text drawn with its position.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let raw = self.raw(events);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                _ => None,
            })
            .collect()
    }

    fn texts(&mut self) -> Vec<String> {
        self.frame(Vec::new()).into_iter().map(|(t, _)| t).collect()
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            let s = self.app.engine().session();
            if !s.panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some())) {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new());
    }

    fn key_with(&mut self, m: Modifiers, key: Key) {
        self.frame(vec![
            Event::ModifiersChanged(m),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        self.settle();
    }

    fn click_text(&mut self, needle: &str) {
        let pos = self.frame(Vec::new()).into_iter().find(|(t, _)| t == needle).map(|(_, p)| p).unwrap_or_else(|| panic!("{needle} not drawn"));
        let at = pos + egui::vec2(6.0, 6.0);
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle();
    }
}

fn s(a: &[&str]) -> Vec<String> {
    a.iter().map(|x| (*x).to_owned()).collect()
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn indicator_is_permanent_and_only_in_restricted_sessions() {
    let t = TempDir::new("ind");
    let root = t.dir("CANARY-gui-31c");
    t.dir("CANARY-gui-31c/src");
    t.dir("CANARY-gui-31c/out");
    let mut free = Gui::new(&root, &[], false);
    assert!(!free.texts().iter().any(|x| x == INDICATOR), "no indicator without restrictions");
    for extra in [s(&[]), s(&["--restrictive-root=false"]), s(&["--read-root", "./src", "--write-root", "./out"])] {
        let mut g = Gui::new(&root, &extra, true);
        for size in [egui::vec2(1200.0, 800.0), egui::vec2(640.0, 480.0), egui::vec2(1920.0, 1080.0)] {
            g.size = size;
            let texts = g.texts();
            assert_eq!(texts.iter().filter(|x| *x == INDICATOR).count(), 1, "{extra:?} at {size:?}: {texts:?}");
            assert!(!texts.iter().any(|x| x.contains("CANARY-gui-31c")), "the host root is not shown in the window: {texts:?}");
        }
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn detail_opens_by_mouse_and_keyboard_and_shows_the_engine_policy() {
    let t = TempDir::new("ind-detail");
    let root = t.dir("r");
    t.dir("r/src");
    let mut g = Gui::new(&root, &s(&["--read-root", "./src", "--write-root", "./out"]), true);
    g.click_text(INDICATOR);
    assert_eq!(g.app.dialog, Some(Dialog::AccessPolicy), "a click opens the detail");
    let texts = g.texts();
    for want in ["Access Policy", "ROOT", "READ", "WRITE", "RESTRICTIVE ROOT", "FALSE", "./src", "./out", "[pending]"] {
        assert!(texts.iter().any(|x| x == want), "{want} missing: {texts:?}");
    }
    assert!(texts.iter().any(|x| x == root.to_str().unwrap()), "the local human detail shows the real root");
    g.key_with(Modifiers::NONE, Key::Escape);
    assert_eq!(g.app.dialog, None, "Escape closes it");
    g.key_with(Modifiers::COMMAND, Key::I);
    assert_eq!(g.app.dialog, Some(Dialog::AccessPolicy), "Ctrl+I opens it");
    assert_eq!(g.app.access_rows().unwrap().rows.len(), 2);
    g.click_text("Close (Esc)");
    assert_eq!(g.app.dialog, None);
    // Nothing in the window edits the policy: it is the same afterwards.
    let after = g.app.engine().access_policy().unwrap().to_json(false);
    assert_eq!(after["read"]["paths"][0]["path"], "/src");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn panels_show_rights_and_virtual_paths() {
    let t = TempDir::new("ind-tags");
    let root = t.dir("r");
    t.dir("r/src/deep");
    t.dir("r/out");
    let mut g = Gui::new(&root, &s(&["--read-root", "./src", "--write-root", "./out"]), true);
    let texts = g.texts();
    assert!(texts.iter().any(|x| x == "[DENIED]"), "the root is only a synthetic ancestor here: {texts:?}");
    assert!(texts.iter().any(|x| x == "/"), "the address bar shows the virtual root: {texts:?}");
    let src = g.app.engine().user_location("/src").unwrap();
    let out = g.app.engine().user_location("/out").unwrap();
    g.app.cmd("nav.goto", serde_json::json!({"target": {"panel": "left"}, "location": src.to_json()})).unwrap();
    g.app.cmd("nav.goto", serde_json::json!({"target": {"panel": "right"}, "location": out.to_json()})).unwrap();
    g.settle();
    let texts = g.texts();
    assert!(texts.iter().any(|x| x == "[RO]") && texts.iter().any(|x| x == "[RW]"), "{texts:?}");
    assert!(texts.iter().any(|x| x == "/src") && texts.iter().any(|x| x == "/out"), "{texts:?}");
    // Home in a restricted session is the virtual root, never the real home.
    let home = g.app.engine().user_location("/").unwrap();
    assert_eq!(g.app.engine().display_location(&home), "/");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn thousands_of_grants_stay_cheap_and_scroll_to_the_end() {
    let t = TempDir::new("ind-many");
    let root = t.dir("r");
    let mut extra = vec!["--write-root".to_owned()];
    extra.extend((0..3000).map(|i| format!("./g{i:04}/a-rather-long-directory-name-to-test-horizontal-scrolling-{i}")));
    let mut g = Gui::new(&root, &extra, true);
    g.key_with(Modifiers::COMMAND, Key::I);
    assert_eq!(g.app.access_rows().unwrap().rows.len(), 3000, "the full list, not a cut");
    let start = Instant::now();
    let texts = g.texts();
    let frame = start.elapsed();
    let rows = texts.iter().filter(|x| x.starts_with("./g")).count();
    assert!(rows > 0 && rows < 100, "only the visible rows are laid out ({rows})");
    assert!(frame < Duration::from_millis(500), "a frame with 3000 grants took {frame:?}");
    // Scroll to the very end with the mouse wheel over the list.
    let over = g.frame(Vec::new()).into_iter().find(|(x, _)| x.starts_with("./g0000")).map(|(_, p)| p).unwrap();
    g.frame(vec![Event::PointerMoved(over)]);
    for _ in 0..200 {
        g.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Page,
            delta: egui::vec2(0.0, -10.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        }]);
    }
    let texts = g.texts();
    assert!(
        texts.iter().any(|x| x.starts_with("./g2999/")),
        "the last grant is reachable: {:?}",
        texts.iter().filter(|x| x.starts_with("./g")).collect::<Vec<_>>()
    );
}

/// Renders a restricted session with the detail open, CPU renderer, to `FC_SHOT` (PPM).
#[test]
#[ignore = "writes a screenshot; run by hand"]
fn screenshot_restricted_session() {
    let Some(out) = std::env::var_os("FC_SHOT") else { return };
    let t = TempDir::new("shot-ap");
    let root = t.dir("Pictures");
    for n in ["2024/IMG_0001.jpg", "2024/IMG_0002.jpg", "2025/IMG_0101.jpg"] {
        t.file(format!("Pictures/Originals/{n}"), b"x");
    }
    t.dir("Pictures/Private");
    let ctx = Context::headless_cli()
        .with_parent_row(true)
        .with_access(Arc::new(policy(&root, &s(&["--read-root", "./Originals", "--write-root", "./Organized"]))));
    let mut app = App::new(Engine::new(ctx));
    let (l, r) = (app.engine().user_location("/Originals/2024").unwrap(), app.engine().user_location("/").unwrap());
    for (side, loc) in [("left", l), ("right", r)] {
        app.cmd("nav.goto", serde_json::json!({"target": {"panel": side}, "location": loc.to_json()})).unwrap();
    }
    app.set_mode(filecraft_ui_egui::ModePref::Dark);
    app.open_access_policy();
    let ctx = egui::Context::default();
    let (w, h) = (1400usize, 860usize);
    let mut sr = egui_software_backend::EguiSoftwareRender::new(egui_software_backend::ColorFieldOrder::Rgba);
    let mut pixels = vec![[0u8; 4]; w * h];
    for frame in 0..6 {
        let raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(w as f32, h as f32))),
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

/// FC.08 step 3a: a sandbox session shows a permanent SANDBOX indicator with its label (and no
/// RESTRICTED SESSION one); the panels show the sandbox.
#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn a_sandbox_session_shows_its_indicator() {
    let t = TempDir::new("ind-sb");
    t.file("base/notes.txt", b"n");
    let store = filecraft_sandbox::Store::open(&t.path().join("state"))
        .unwrap()
        .with_disk_reserve(filecraft_sandbox::DiskReserve { min_bytes: 0, percent: 0 });
    let base = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let opts = filecraft_sandbox::CreateOptions { label: Some("night-01".into()), ..Default::default() };
    let sb = filecraft_sandbox::Shared::new(store.create(&base, &opts).unwrap());
    let mut app = App::new(Engine::new(Context::desktop().with_sandbox(sb)));
    let root = app.engine().sandbox_root().unwrap();
    app.open_locations(&root, &root);
    let mut g = Gui { app, ctx: egui::Context::default(), size: egui::vec2(1200.0, 800.0) };
    g.settle();
    let texts = g.texts();
    assert!(texts.iter().any(|x| x.starts_with("SANDBOX night-01")), "{texts:?}");
    assert!(!texts.iter().any(|x| x == INDICATOR));
    assert!(texts.iter().any(|x| x == "notes"), "the sandbox in the panel (name and extension are columns): {texts:?}");
}

/// AT-FC-AP-05B: an explicit root and a sandbox together show both indicators, independently
/// (ADDON §5: Safe Mode, SandboxFS and UNSAFE indicators stay separate).
#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn a_sandbox_under_a_root_shows_both_indicators() {
    let t = TempDir::new("ind-sb-root");
    t.file("base/notes.txt", b"n");
    let store = filecraft_sandbox::Store::open(&t.path().join("state"))
        .unwrap()
        .with_disk_reserve(filecraft_sandbox::DiskReserve { min_bytes: 0, percent: 0 });
    let base = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let sb = filecraft_sandbox::Shared::new(store.create(&base, &filecraft_sandbox::CreateOptions::default()).unwrap());
    let ctx = Context::desktop().with_sandbox(sb).with_access(Arc::new(policy(t.path(), &[])));
    let mut app = App::new(Engine::new(ctx));
    let root = app.engine().sandbox_root().unwrap();
    app.open_locations(&root, &root);
    let mut g = Gui { app, ctx: egui::Context::default(), size: egui::vec2(1200.0, 800.0) };
    g.settle();
    let texts = g.texts();
    assert!(texts.iter().any(|x| x == INDICATOR), "{texts:?}");
    assert!(texts.iter().any(|x| x.starts_with("SANDBOX ")), "{texts:?}");
}
