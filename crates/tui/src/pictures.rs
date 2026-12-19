//! Pictures in a terminal (FC-VIEW-01): two pixels per cell, the upper half block in the colour
//! of the upper one on the colour of the lower one. Nothing the terminal would have to support
//! besides colours.

use std::sync::Arc;

use filecraft_frontend::FullPicture;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

/// A picture fitted to some cells.
pub struct Fitted {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The size of `w`×`h` pixels shown in `room` cells: smaller, never larger.
fn fit(w: usize, h: usize, room: Rect) -> (usize, usize) {
    let (rw, rh) = (f64::from(room.width), f64::from(room.height) * 2.0);
    let scale = (rw / w.max(1) as f64).min(rh / h.max(1) as f64).min(1.0);
    (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1))
}

/// Averages the pixels that fall into one (box filter), transparent ones by their share.
pub fn scale(rgba: &[u8], w: usize, h: usize, room: Rect) -> Fitted {
    let (tw, th) = fit(w, h, room);
    if (tw, th) == (w, h) {
        return Fitted { width: w, height: h, rgba: rgba.to_vec() };
    }
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1).min(h));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1).min(w));
            let (mut sum, mut alpha, mut n) = ([0u64; 3], 0u64, 0u64);
            for y in y0..y1 {
                for p in rgba[(y * w + x0) * 4..(y * w + x1) * 4].chunks_exact(4) {
                    let a = u64::from(p[3]);
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += u64::from(*c) * a;
                    }
                    alpha += a;
                    n += 1;
                }
            }
            out.extend(sum.map(|s| s.checked_div(alpha).unwrap_or(0) as u8));
            out.push((alpha / n.max(1)) as u8);
        }
    }
    Fitted { width: tw, height: th, rgba: out }
}

/// Draws `p` in the middle of `room`; what is mostly transparent keeps the panel's colour.
pub fn draw(buf: &mut Buffer, room: Rect, p: &Fitted) {
    let rows = p.height.div_ceil(2);
    let left = room.x + (usize::from(room.width).saturating_sub(p.width) / 2) as u16;
    let top = room.y + (usize::from(room.height).saturating_sub(rows) / 2) as u16;
    let pixel = |x: usize, y: usize| {
        let at = (y * p.width + x) * 4;
        p.rgba.get(at..at + 4).filter(|c| c[3] >= 128).map(|c| Color::Rgb(c[0], c[1], c[2]))
    };
    for row in 0..rows.min(usize::from(room.height)) {
        for x in 0..p.width.min(usize::from(room.width)) {
            let cell = &mut buf[(left + x as u16, top + row as u16)];
            let (symbol, style) = match (pixel(x, row * 2), pixel(x, row * 2 + 1)) {
                (Some(up), Some(down)) => ("▀", Style::new().fg(up).bg(down)),
                (Some(up), None) => ("▀", Style::new().fg(up)),
                (None, Some(down)) => ("▄", Style::new().fg(down)),
                (None, None) => continue,
            };
            cell.set_symbol(symbol).set_style(style);
        }
    }
}

/// The last frame of the F3 viewer as it was drawn: scaling a large picture takes a while.
#[derive(Default)]
pub struct Cache {
    key: Option<(usize, usize, Rect)>,
    fitted: Option<Fitted>,
}

impl Cache {
    pub fn get(&mut self, p: &Arc<FullPicture>, frame: usize, room: Rect) -> Option<&Fitted> {
        let key = (Arc::as_ptr(p) as usize, frame, room);
        if self.key != Some(key) {
            let f = p.frames.get(frame)?;
            self.fitted = Some(scale(&f.rgba, p.width as usize, p.height as usize, room));
            self.key = Some(key);
        }
        self.fitted.as_ref()
    }
}
