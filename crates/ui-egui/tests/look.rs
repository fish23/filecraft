//! D-24: harvested Craft themes (light + dark), FileCraft's own theme, Lucide icons.

use egui::{Color32, pos2};
use filecraft_ui_egui::{icons, theme};

fn luminance(c: Color32) -> f64 {
    let ch = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

fn contrast(a: Color32, b: Color32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn filecraft_theme_has_dark_and_light_matching_the_mockup() {
    let dark = theme::base_palette(true);
    let light = theme::base_palette(false);
    assert!(dark.dark && !light.dark);
    assert_eq!(dark.background, Color32::from_rgb(0x0f, 0x13, 0x1a), "sampled from the approved mockup");
    assert_eq!(dark.selected, Color32::from_rgb(0x2a, 0x3e, 0x68));
    assert!(luminance(light.panel) > luminance(dark.panel) + 0.5);
}

#[test]
fn every_harvested_theme_resolves_in_each_mode_it_declares_with_readable_text() {
    let themes = theme::themes();
    assert_eq!(themes.len(), 17, "FileCraft, Classic Commander, High Contrast + 14 Craft themes");
    assert_eq!(themes[0].id, "filecraft");
    let (mut modes, mut lights) = (0, 0);
    for t in &themes {
        assert!(t.has_dark || t.has_light, "{} has no mode", t.id);
        for dark in [true, false] {
            let p = t.palette(dark, &theme::base_palette(dark));
            assert_eq!(p.is_some(), t.has(dark), "{} {dark}", t.id);
            let Some(p) = p else { continue };
            modes += 1;
            lights += usize::from(!dark);
            assert_eq!(p.dark, dark);
            let c = contrast(p.text, p.panel);
            assert!(c >= 4.5, "{} ({}) text on panel contrast {c:.2}", t.id, if dark { "dark" } else { "light" });
            assert!(contrast(p.muted, p.panel) >= 4.5 && contrast(p.faint, p.panel) >= 3.0, "{} muted/faint", t.id);
            let c = contrast(p.selected_text, p.selected);
            assert!(c >= 3.0, "{} ({}) text on the cursor row {c:.2}", t.id, if dark { "dark" } else { "light" });
        }
    }
    assert!(lights >= 8, "light mode is a first-class mode: {lights} themes have it");
    assert!(modes >= 20);
}

#[test]
fn every_lucide_icon_parses_inside_its_box() {
    assert!(fc_craft_assets::LUCIDE.len() >= 25);
    for (name, _) in fc_craft_assets::LUCIDE {
        let icon = icons::get(name);
        assert!(!icon.subpaths.is_empty(), "{name} drew nothing");
        for (pts, _) in &icon.subpaths {
            for p in pts {
                assert!((-0.5..=24.5).contains(&p.x) && (-0.5..=24.5).contains(&p.y), "{name}: {p:?} outside the 24-unit box");
            }
        }
    }
}

#[test]
fn svg_reader_handles_arcs_relative_moves_and_packed_numbers() {
    // Lucide's info icon: a circle, a line and a dot.
    let info = icons::get("info");
    assert_eq!(info.subpaths.len(), 3);
    // An arc ends exactly at its endpoint; packed flags and numbers ("0 0 1-2 2").
    let i = icons::parse(r#"<svg><path d="M4 4a2 2 0 0 1-2 2"/></svg>"#);
    let last = *i.subpaths[0].0.last().unwrap();
    assert!(last.distance(pos2(2.0, 6.0)) < 0.01, "{last:?}");
    let i = icons::parse(r#"<svg><path d="M1 1h.01"/></svg>"#);
    assert_eq!(i.subpaths[0].0.len(), 2, "a dot is two points");
    let i = icons::parse(r#"<svg><rect width="7" height="7" x="3" y="3" rx="1"/></svg>"#);
    assert!(i.subpaths[0].1, "rect is closed");
}

#[test]
fn folder_outline_triangulates_into_a_solid_icon() {
    let folder = icons::get("folder");
    let (pts, closed) = &folder.subpaths[0];
    assert!(closed);
    let mut pts = pts.clone();
    pts.dedup_by(|a, b| a.distance(*b) < 0.01);
    if pts.first().unwrap().distance(*pts.last().unwrap()) < 0.01 {
        pts.pop();
    }
    let tris = icons::triangulate(&pts);
    assert_eq!(tris.len(), pts.len() - 2, "ear clipping covers the whole concave outline");
}

#[test]
fn file_kinds_follow_extensions() {
    use icons::FileKind as K;
    for (name, dir, kind) in [
        ("x", true, K::Dir),
        ("a.tar.gz", false, K::Archive),
        ("main.rs", false, K::Code),
        ("README.md", false, K::Markdown),
        ("P.JPG", false, K::Image),
        ("notes.txt", false, K::Text),
        ("doc.pdf", false, K::Pdf),
        ("Makefile", false, K::Code),
        ("blob", false, K::Other),
    ] {
        assert_eq!(icons::file_kind(name, dir), kind, "{name}");
    }
}
