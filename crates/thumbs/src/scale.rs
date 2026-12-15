//! Box-filter downscaling fed row by row, so a large picture never needs to be held whole.

use crate::Thumb;

/// The size `w`×`h` takes inside `max`×`max`.
pub(crate) fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    let long = u64::from(w.max(h));
    let side = |s: u32| ((u64::from(s) * u64::from(max) + long / 2) / long).max(1) as u32;
    (side(w), side(h))
}

pub(crate) struct Scaler {
    src: (u32, u32),
    dst: (u32, u32),
    /// Target column of each source column.
    column: Vec<u32>,
    /// Per target pixel: alpha-weighted red, green, blue, alpha, count.
    sums: Vec<[u64; 5]>,
    row: u32,
    /// Full size (D-42 c, the picture viewer): the rows as they come, no sums.
    direct: Option<Vec<u8>>,
}

impl Scaler {
    pub fn new(width: u32, height: u32, max: u32) -> Scaler {
        let dst = fit(width, height, max);
        if dst == (width, height) {
            let direct = Some(Vec::with_capacity(width as usize * height as usize * 4));
            return Scaler { src: dst, dst, column: Vec::new(), sums: Vec::new(), row: 0, direct };
        }
        let column = (0..width).map(|x| (u64::from(x) * u64::from(dst.0) / u64::from(width)) as u32).collect();
        Scaler { src: (width, height), dst, column, sums: vec![[0; 5]; (dst.0 * dst.1) as usize], row: 0, direct: None }
    }

    /// The next source row, `width` RGBA pixels. Rows beyond the height are ignored.
    pub fn row(&mut self, rgba: &[u8]) {
        if self.row >= self.src.1 {
            return;
        }
        if let Some(out) = self.direct.as_mut() {
            let n = self.src.0 as usize * 4;
            out.extend_from_slice(&rgba[..n.min(rgba.len())]);
            out.resize(out.len() + n.saturating_sub(rgba.len()), 0);
            self.row += 1;
            return;
        }
        let y = (u64::from(self.row) * u64::from(self.dst.1) / u64::from(self.src.1)) as usize;
        let line = y * self.dst.0 as usize;
        for (px, &x) in rgba.chunks_exact(4).zip(&self.column) {
            let a = u64::from(px[3]);
            let s = &mut self.sums[line + x as usize];
            s[0] += u64::from(px[0]) * a;
            s[1] += u64::from(px[1]) * a;
            s[2] += u64::from(px[2]) * a;
            s[3] += a;
            s[4] += 1;
        }
        self.row += 1;
    }

    pub fn finish(self) -> Thumb {
        if let Some(mut rgba) = self.direct {
            // Rows that never came stay clear.
            rgba.resize(self.dst.0 as usize * self.dst.1 as usize * 4, 0);
            return Thumb { width: self.dst.0, height: self.dst.1, rgba };
        }
        let mut rgba = Vec::with_capacity(self.sums.len() * 4);
        for [r, g, b, a, n] in self.sums {
            // A fully transparent or empty cell divides by zero: it stays black and clear.
            let color = |c: u64| (c + a / 2).checked_div(a).unwrap_or(0) as u8;
            let alpha = (a + n / 2).checked_div(n).unwrap_or(0) as u8;
            rgba.extend_from_slice(&[color(r), color(g), color(b), alpha]);
        }
        Thumb { width: self.dst.0, height: self.dst.1, rgba }
    }
}

/// A whole RGBA picture scaled to fit.
pub(crate) fn scale(width: u32, height: u32, rgba: &[u8], max: u32) -> Thumb {
    let mut s = Scaler::new(width, height, max);
    for row in rgba.chunks_exact(width as usize * 4) {
        s.row(row);
    }
    s.finish()
}
