//! Lucide icons (harvested as SVG data, D-24) drawn as egui shapes, and file-type icons composed
//! on top of them. A small SVG reader covers what Lucide uses: `path` (M L H V C S Q T A Z),
//! `circle`, `rect` (with `rx`), `line`, `polyline`, `polygon`. No rasteriser, no new dependency.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// One icon as polylines in Lucide's 24-unit box.
#[derive(Clone, Debug, Default)]
pub struct Icon {
    pub subpaths: Vec<(Vec<Pos2>, bool)>,
}

const CURVE_STEPS: usize = 10;

/// The next SVG number at `*i` ("1.5-2", ".5.5", "1e-3": separators may be omitted).
fn next_number(s: &str, i: &mut usize) -> Option<f32> {
    let b = s.as_bytes();
    while *i < b.len() && !(b[*i].is_ascii_digit() || matches!(b[*i], b'.' | b'-' | b'+')) {
        *i += 1;
    }
    if *i >= b.len() {
        return None;
    }
    let start = *i;
    *i += 1;
    let (mut dot, mut exp) = (b[start] == b'.', false);
    while *i < b.len() {
        match b[*i] {
            c if c.is_ascii_digit() => *i += 1,
            b'.' if !dot && !exp => {
                dot = true;
                *i += 1;
            }
            b'e' | b'E' if !exp => {
                exp = true;
                *i += 1;
                if *i < b.len() && matches!(b[*i], b'-' | b'+') {
                    *i += 1;
                }
            }
            _ => break,
        }
    }
    s[start..*i].parse().ok()
}

fn numbers(s: &str) -> Vec<f32> {
    let mut i = 0;
    std::iter::from_fn(|| next_number(s, &mut i)).collect()
}

/// Arc arguments: the two flags are single digits that may touch the next number ("0 011 2").
fn arc_args(s: &str) -> Vec<f32> {
    let b = s.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    loop {
        if matches!(out.len() % 7, 3 | 4) {
            while i < b.len() && !matches!(b[i], b'0' | b'1') {
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            out.push(f32::from(b[i] - b'0'));
            i += 1;
        } else {
            match next_number(s, &mut i) {
                Some(v) => out.push(v),
                None => break,
            }
        }
    }
    out
}

fn cubic(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, out: &mut Vec<Pos2>) {
    for i in 1..=CURVE_STEPS {
        let t = i as f32 / CURVE_STEPS as f32;
        let u = 1.0 - t;
        out.push((p0.to_vec2() * u * u * u + p1.to_vec2() * 3.0 * u * u * t + p2.to_vec2() * 3.0 * u * t * t + p3.to_vec2() * t * t * t).to_pos2());
    }
}

/// SVG arc, endpoint form to centre form (SVG 1.1 F.6.5).
#[allow(clippy::too_many_arguments)]
fn arc(p0: Pos2, rx: f32, ry: f32, rot: f32, large: bool, sweep: bool, p1: Pos2, out: &mut Vec<Pos2>) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || p0 == p1 {
        out.push(p1);
        return;
    }
    let (s, c) = rot.to_radians().sin_cos();
    let dx = (p0.x - p1.x) / 2.0;
    let dy = (p0.y - p1.y) / 2.0;
    let x1 = c * dx + s * dy;
    let y1 = -s * dx + c * dy;
    let l = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
    if large == sweep {
        k = -k;
    }
    let cx1 = k * rx * y1 / ry;
    let cy1 = -k * ry * x1 / rx;
    let cx = c * cx1 - s * cy1 + (p0.x + p1.x) / 2.0;
    let cy = s * cx1 + c * cy1 + (p0.y + p1.y) / 2.0;
    let ang = |ux: f32, uy: f32, vx: f32, vy: f32| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = ang(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut dt = ang((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
    if !sweep && dt > 0.0 {
        dt -= std::f32::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f32::consts::TAU;
    }
    let steps = ((dt.abs() / std::f32::consts::TAU) * 32.0).ceil().max(2.0) as usize;
    for i in 1..=steps {
        let t = t1 + dt * i as f32 / steps as f32;
        let (st, ct) = t.sin_cos();
        out.push(pos2(cx + c * rx * ct - s * ry * st, cy + s * rx * ct + c * ry * st));
    }
}

fn path(d: &str, icon: &mut Icon) {
    let mut cur = Pos2::ZERO;
    let mut start = Pos2::ZERO;
    let mut last_ctrl: Option<Pos2> = None;
    let mut pts: Vec<Pos2> = Vec::new();
    let flush = |pts: &mut Vec<Pos2>, closed: bool, icon: &mut Icon| {
        if !pts.is_empty() {
            icon.subpaths.push((std::mem::take(pts), closed));
        }
    };
    // Split into commands.
    let mut cmds: Vec<(char, &str)> = Vec::new();
    let mut idx = None;
    for (i, ch) in d.char_indices() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if let Some((c, s)) = idx {
                cmds.push((c, &d[s..i]));
            }
            idx = Some((ch, i + 1));
        }
    }
    if let Some((c, s)) = idx {
        cmds.push((c, &d[s..]));
    }
    for (cmd, args) in cmds {
        let rel = cmd.is_ascii_lowercase();
        let base = |p: Pos2, cur: Pos2| if rel { cur + p.to_vec2() } else { p };
        match cmd.to_ascii_uppercase() {
            'M' => {
                flush(&mut pts, false, icon);
                let n = numbers(args);
                for (i, xy) in n.chunks_exact(2).enumerate() {
                    cur = base(pos2(xy[0], xy[1]), cur);
                    if i == 0 {
                        start = cur;
                    }
                    pts.push(cur);
                }
                last_ctrl = None;
            }
            'L' => {
                for xy in numbers(args).chunks_exact(2) {
                    cur = base(pos2(xy[0], xy[1]), cur);
                    pts.push(cur);
                }
                last_ctrl = None;
            }
            'H' => {
                for x in numbers(args) {
                    cur = pos2(if rel { cur.x + x } else { x }, cur.y);
                    pts.push(cur);
                }
                last_ctrl = None;
            }
            'V' => {
                for y in numbers(args) {
                    cur = pos2(cur.x, if rel { cur.y + y } else { y });
                    pts.push(cur);
                }
                last_ctrl = None;
            }
            'C' => {
                for c in numbers(args).chunks_exact(6) {
                    let (p1, p2, p3) = (base(pos2(c[0], c[1]), cur), base(pos2(c[2], c[3]), cur), base(pos2(c[4], c[5]), cur));
                    cubic(cur, p1, p2, p3, &mut pts);
                    last_ctrl = Some(p2);
                    cur = p3;
                }
            }
            'S' => {
                for c in numbers(args).chunks_exact(4) {
                    let p1 = last_ctrl.map_or(cur, |lc| cur + (cur - lc));
                    let (p2, p3) = (base(pos2(c[0], c[1]), cur), base(pos2(c[2], c[3]), cur));
                    cubic(cur, p1, p2, p3, &mut pts);
                    last_ctrl = Some(p2);
                    cur = p3;
                }
            }
            'Q' => {
                for c in numbers(args).chunks_exact(4) {
                    let (q, p3) = (base(pos2(c[0], c[1]), cur), base(pos2(c[2], c[3]), cur));
                    let p1 = cur + (q - cur) * (2.0 / 3.0);
                    let p2 = p3 + (q - p3) * (2.0 / 3.0);
                    cubic(cur, p1, p2, p3, &mut pts);
                    last_ctrl = Some(q);
                    cur = p3;
                }
            }
            'T' => {
                for c in numbers(args).chunks_exact(2) {
                    let q = last_ctrl.map_or(cur, |lc| cur + (cur - lc));
                    let p3 = base(pos2(c[0], c[1]), cur);
                    cubic(cur, cur + (q - cur) * (2.0 / 3.0), p3 + (q - p3) * (2.0 / 3.0), p3, &mut pts);
                    last_ctrl = Some(q);
                    cur = p3;
                }
            }
            'A' => {
                for a in arc_args(args).chunks_exact(7) {
                    let p1 = base(pos2(a[5], a[6]), cur);
                    arc(cur, a[0], a[1], a[2], a[3] != 0.0, a[4] != 0.0, p1, &mut pts);
                    cur = p1;
                }
                last_ctrl = None;
            }
            'Z' => {
                flush(&mut pts, true, icon);
                cur = start;
                pts.push(cur);
                last_ctrl = None;
            }
            _ => {}
        }
    }
    if pts.len() > 1 {
        icon.subpaths.push((pts, false));
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = tag.find(&key)? + key.len();
    let rest = &tag[i..];
    Some(&rest[..rest.find('"')?])
}

fn num(tag: &str, name: &str) -> f32 {
    attr(tag, name).and_then(|v| v.parse().ok()).unwrap_or(0.0)
}

/// Reads a Lucide SVG.
pub fn parse(svg: &str) -> Icon {
    let mut icon = Icon::default();
    for tag in svg.split('<').skip(1) {
        let tag = tag.split('>').next().unwrap_or("");
        let name = tag.split_whitespace().next().unwrap_or("");
        let tag = &format!(" {tag}");
        match name {
            "path" => path(attr(tag, "d").unwrap_or(""), &mut icon),
            "line" => icon.subpaths.push((vec![pos2(num(tag, "x1"), num(tag, "y1")), pos2(num(tag, "x2"), num(tag, "y2"))], false)),
            "polyline" | "polygon" => {
                let pts = numbers(attr(tag, "points").unwrap_or("")).chunks_exact(2).map(|p| pos2(p[0], p[1])).collect();
                icon.subpaths.push((pts, name == "polygon"));
            }
            "circle" => {
                let (c, r) = (pos2(num(tag, "cx"), num(tag, "cy")), num(tag, "r"));
                let pts = (0..32).map(|i| c + egui::Vec2::angled(i as f32 / 32.0 * std::f32::consts::TAU) * r).collect();
                icon.subpaths.push((pts, true));
            }
            "rect" => {
                let (x, y, w, h) = (num(tag, "x"), num(tag, "y"), num(tag, "width"), num(tag, "height"));
                let r = num(tag, "rx").min(w / 2.0).min(h / 2.0);
                let d = format!(
                    "M{} {}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}a{r} {r} 0 0 1 -{r} -{r}v-{}a{r} {r} 0 0 1 {r} -{r}z",
                    x + r,
                    y,
                    w - 2.0 * r,
                    h - 2.0 * r,
                    w - 2.0 * r,
                    h - 2.0 * r
                );
                path(&d, &mut icon);
            }
            _ => {}
        }
    }
    icon
}

/// Every harvested Lucide icon, parsed once.
pub fn get(name: &str) -> Arc<Icon> {
    static CACHE: OnceLock<HashMap<&'static str, Arc<Icon>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| fc_craft_assets::LUCIDE.iter().map(|(n, svg)| (*n, Arc::new(parse(svg)))).collect());
    map.get(name).cloned().unwrap_or_default()
}

fn map(rect: Rect, mirror: bool) -> impl Fn(Pos2) -> Pos2 {
    let s = rect.width().min(rect.height()) / 24.0;
    let o = rect.center() - vec2(12.0, 12.0) * s;
    move |p: Pos2| {
        let x = if mirror { 24.0 - p.x } else { p.x };
        o + vec2(x, p.y) * s
    }
}

/// Strokes an icon into `rect` (Lucide's 2-unit stroke, scaled).
pub fn paint(painter: &Painter, name: &str, rect: Rect, color: Color32) {
    paint_icon(painter, &get(name), rect, color, false);
}

/// Same, mirrored left-right (forward from back).
pub fn paint_mirrored(painter: &Painter, name: &str, rect: Rect, color: Color32) {
    paint_icon(painter, &get(name), rect, color, true);
}

fn paint_icon(painter: &Painter, icon: &Icon, rect: Rect, color: Color32, mirror: bool) {
    let f = map(rect, mirror);
    let w = (rect.width().min(rect.height()) / 24.0 * 2.0).max(1.0);
    let stroke = Stroke::new(w, color);
    for (pts, closed) in &icon.subpaths {
        let pts: Vec<Pos2> = pts.iter().map(|p| f(*p)).collect();
        if pts.len() == 1 || pts.windows(2).all(|w| w[0].distance(w[1]) < 0.01) {
            painter.circle_filled(pts[0], w / 2.0, color); // Lucide's dots: "M3 5h.01"
        } else if *closed {
            painter.add(Shape::closed_line(pts, stroke));
        } else {
            painter.add(Shape::line(pts, stroke));
        }
    }
}

/// Ear clipping for one simple polygon (the folder outline is concave).
pub fn triangulate(pts: &[Pos2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum();
    let ccw = area > 0.0;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::new();
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let cr = cross(pts[a], pts[b], pts[c]);
            if (cr > 0.0) != ccw || cr.abs() < 1e-6 {
                continue;
            }
            let inside = idx.iter().any(|&j| {
                if j == a || j == b || j == c {
                    return false;
                }
                let p = pts[j];
                let (d1, d2, d3) = (cross(pts[a], pts[b], p), cross(pts[b], pts[c], p), cross(pts[c], pts[a], p));
                if ccw { d1 > 0.0 && d2 > 0.0 && d3 > 0.0 } else { d1 < 0.0 && d2 < 0.0 && d3 < 0.0 }
            });
            if !inside {
                out.push([a, b, c]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            idx.remove(0); // degenerate input: drop a vertex rather than loop
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Fills an icon's first closed outline (e.g. a solid folder).
pub fn fill(painter: &Painter, name: &str, rect: Rect, color: Color32) {
    let icon = get(name);
    let f = map(rect, false);
    let Some((pts, _)) = icon.subpaths.iter().find(|(p, c)| *c && p.len() > 2) else { return };
    let mut pts: Vec<Pos2> = pts.iter().map(|p| f(*p)).collect();
    pts.dedup_by(|a, b| a.distance(*b) < 0.01);
    if pts.first().zip(pts.last()).is_some_and(|(a, b)| a.distance(*b) < 0.01) {
        pts.pop();
    }
    let mut mesh = egui::Mesh::default();
    for p in &pts {
        mesh.colored_vertex(*p, color);
    }
    for [a, b, c] in triangulate(&pts) {
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    painter.add(Shape::mesh(mesh));
}

/// What a file looks like in a panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    Dir,
    Archive,
    Code,
    Markdown,
    Image,
    Text,
    Pdf,
    Other,
}

pub fn file_kind(name: &str, is_dir: bool) -> FileKind {
    if is_dir {
        return FileKind::Dir;
    }
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    let archive = ["zip", "tar", "gz", "tgz", "xz", "bz2", "zst", "7z", "rar", "deb", "rpm", "jar"];
    let code = [
        "rs", "c", "h", "cpp", "hpp", "cc", "py", "js", "ts", "tsx", "jsx", "go", "java", "kt", "sh", "bash", "toml", "json", "yaml", "yml", "xml",
        "html", "css", "lua", "rb", "php", "swift", "zig", "nix", "sql", "mk", "cmake", "lock",
    ];
    let image = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif", "heic", "jxl"];
    let text = ["txt", "log", "csv", "tsv", "ini", "cfg", "conf", "rst", "nfo"];
    match ext {
        e if archive.contains(&e) => FileKind::Archive,
        e if code.contains(&e) => FileKind::Code,
        "md" | "markdown" => FileKind::Markdown,
        e if image.contains(&e) => FileKind::Image,
        e if text.contains(&e) => FileKind::Text,
        "pdf" => FileKind::Pdf,
        _ if matches!(lower.as_str(), "makefile" | "dockerfile" | "cargo.toml") => FileKind::Code,
        _ if matches!(lower.as_str(), "readme" | "license" | "copying") => FileKind::Text,
        _ => FileKind::Other,
    }
}

/// Colours of the file-type icons, tuned per mode.
pub fn kind_color(kind: FileKind, dark: bool, faint: Color32) -> Color32 {
    let (d, l) = match kind {
        FileKind::Dir => ((84, 164, 246), (52, 124, 222)),
        FileKind::Archive => ((150, 156, 170), (110, 116, 130)),
        FileKind::Code => ((139, 124, 246), (104, 84, 214)),
        FileKind::Markdown => ((126, 146, 190), (80, 100, 150)),
        FileKind::Image => ((64, 186, 160), (22, 140, 116)),
        FileKind::Text => return faint,
        FileKind::Pdf => ((243, 101, 86), (200, 55, 45)),
        FileKind::Other => return faint,
    };
    let (r, g, b) = if dark { d } else { l };
    Color32::from_rgb(r, g, b)
}

/// The icon of an entry: Lucide's folder (filled) or file outline with a small mark for the
/// kind (FileCraft's own marks, drawn in the same 24-unit grid).
pub fn paint_file(painter: &Painter, kind: FileKind, rect: Rect, dark: bool, faint: Color32) {
    let color = kind_color(kind, dark, faint);
    if kind == FileKind::Dir {
        fill(painter, "folder", rect, color);
        return;
    }
    paint(painter, "file", rect, color);
    let f = map(rect, false);
    let s = rect.width().min(rect.height()) / 24.0;
    let stroke = Stroke::new((1.6 * s).max(1.0), color);
    let line = |a: (f32, f32), b: (f32, f32)| Shape::line_segment([f(pos2(a.0, a.1)), f(pos2(b.0, b.1))], stroke);
    match kind {
        FileKind::Text => {
            for y in [12.5, 15.5, 18.5] {
                painter.add(line((8.0, y), (16.0, y)));
            }
        }
        FileKind::Code => {
            painter.add(Shape::line(vec![f(pos2(10.0, 12.5)), f(pos2(8.0, 15.0)), f(pos2(10.0, 17.5))], stroke));
            painter.add(Shape::line(vec![f(pos2(14.0, 12.5)), f(pos2(16.0, 15.0)), f(pos2(14.0, 17.5))], stroke));
        }
        FileKind::Archive => {
            for (i, y) in [5.0, 8.0, 11.0, 14.0].into_iter().enumerate() {
                let x = if i % 2 == 0 { 9.0 } else { 11.0 };
                painter.add(line((x, y), (x + 2.0, y)));
            }
            painter.add(Shape::rect_stroke(Rect::from_min_max(f(pos2(9.0, 16.0)), f(pos2(13.0, 19.5))), 1.0, stroke, egui::StrokeKind::Middle));
        }
        FileKind::Image => {
            painter.circle_filled(f(pos2(10.0, 12.0)), 1.3 * s, color);
            painter.add(Shape::line(
                vec![f(pos2(7.0, 19.0)), f(pos2(11.0, 15.0)), f(pos2(13.0, 17.0)), f(pos2(15.0, 14.5)), f(pos2(17.0, 19.0))],
                stroke,
            ));
        }
        FileKind::Markdown => {
            painter.add(Shape::line(
                vec![f(pos2(7.5, 18.0)), f(pos2(7.5, 12.0)), f(pos2(10.0, 15.0)), f(pos2(12.5, 12.0)), f(pos2(12.5, 18.0))],
                stroke,
            ));
            painter.add(line((15.5, 12.0), (15.5, 18.0)));
            painter.add(Shape::line(vec![f(pos2(13.8, 16.2)), f(pos2(15.5, 18.0)), f(pos2(17.2, 16.2))], stroke));
        }
        FileKind::Pdf => {
            painter.add(Shape::line(
                vec![f(pos2(8.0, 18.0)), f(pos2(11.5, 11.5)), f(pos2(13.0, 15.0)), f(pos2(16.5, 17.0)), f(pos2(8.0, 18.0))],
                stroke,
            ));
        }
        FileKind::Dir | FileKind::Other => {}
    }
}
