//! JPEG (Huffman, 8 bit): baseline and extended sequential in full or by DC only; progressive
//! from its DC scans. Grey, YCbCr and Adobe RGB.

use crate::scale::scale;
use crate::{Thumb, ThumbError, check_size};

const DAMAGED: ThumbError = ThumbError::Damaged("jpeg");
/// Above this many pixels only the DC coefficients are read.
const MAX_FULL: u64 = 4_000_000;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43,
    36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Default, Clone)]
struct Huffman {
    /// Per code length 1..16: largest code, and index of the first value minus the first code.
    max: [i32; 17],
    offset: [i32; 17],
    values: Vec<u8>,
    defined: bool,
}

impl Huffman {
    fn new(counts: &[u8], values: &[u8]) -> Result<Huffman, ThumbError> {
        let mut h = Huffman { max: [-1; 17], offset: [0; 17], values: values.to_vec(), defined: true };
        let (mut code, mut index) = (0i32, 0i32);
        for len in 1..=16 {
            let n = i32::from(counts[len - 1]);
            h.offset[len] = index - code;
            if n > 0 {
                h.max[len] = code + n - 1;
            }
            code += n;
            index += n;
            if code > 1 << len {
                return Err(DAMAGED);
            }
            code <<= 1;
        }
        Ok(h)
    }
}

/// Bits of entropy-coded data: `FF 00` is a stuffed `FF`, any other marker ends the data.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    buffer: u32,
    have: u32,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, ThumbError> {
        if self.have == 0 {
            let b = *self.data.get(self.at).ok_or(DAMAGED)?;
            if b == 0xff {
                if self.data.get(self.at + 1) != Some(&0) {
                    return Err(DAMAGED);
                }
                self.at += 2;
            } else {
                self.at += 1;
            }
            self.buffer = u32::from(b);
            self.have = 8;
        }
        self.have -= 1;
        Ok((self.buffer >> self.have) & 1)
    }

    fn symbol(&mut self, h: &Huffman) -> Result<u8, ThumbError> {
        let mut code = 0i32;
        for len in 1..=16 {
            code = code << 1 | self.bit()? as i32;
            if code <= h.max[len] {
                return h.values.get(usize::try_from(code + h.offset[len]).map_err(|_| DAMAGED)?).copied().ok_or(DAMAGED);
            }
        }
        Err(DAMAGED)
    }

    /// `n` bits as a signed value (JPEG's EXTEND).
    fn value(&mut self, n: u8) -> Result<i32, ThumbError> {
        if n > 16 {
            return Err(DAMAGED);
        }
        let mut v = 0i32;
        for _ in 0..n {
            v = v << 1 | self.bit()? as i32;
        }
        Ok(if n > 0 && v < 1 << (n - 1) { v - (1 << n) + 1 } else { v })
    }

    /// Skips the restart marker between two intervals.
    fn restart(&mut self) -> Result<(), ThumbError> {
        self.have = 0;
        match self.data.get(self.at..self.at + 2) {
            Some([0xff, m]) if (0xd0..=0xd7).contains(m) => {
                self.at += 2;
                Ok(())
            }
            _ => Err(DAMAGED),
        }
    }
}

struct Component {
    id: u8,
    h: u32,
    v: u32,
    quant: usize,
    /// Blocks across and down that belong to the picture.
    blocks: (u32, u32),
    /// Blocks across including the MCU padding.
    stride: u32,
    /// Samples of the decoded plane: one per block (DC) or 64.
    plane: Vec<u8>,
    done: bool,
}

struct Frame {
    width: u32,
    height: u32,
    progressive: bool,
    components: Vec<Component>,
    max: (u32, u32),
    /// Only the DC of each block is kept.
    dc_only: bool,
}

impl Frame {
    fn mcus(&self) -> (u32, u32) {
        (self.width.div_ceil(8 * self.max.0), self.height.div_ceil(8 * self.max.1))
    }

    /// Samples per block side of the decoded planes.
    fn block(&self) -> u32 {
        if self.dc_only { 1 } else { 8 }
    }
}

fn frame(data: &[u8], progressive: bool, max: u32) -> Result<Frame, ThumbError> {
    if data.len() < 6 || data[0] != 8 {
        return Err(ThumbError::Unsupported);
    }
    let height = u32::from(u16::from_be_bytes([data[1], data[2]]));
    let width = u32::from(u16::from_be_bytes([data[3], data[4]]));
    check_size(width, height)?;
    let n = usize::from(data[5]);
    if n != 1 && n != 3 {
        return Err(ThumbError::Unsupported);
    }
    let mut components = Vec::new();
    for c in data.get(6..6 + 3 * n).ok_or(DAMAGED)?.chunks_exact(3) {
        let (h, v, quant) = (u32::from(c[1] >> 4), u32::from(c[1] & 15), usize::from(c[2]));
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || quant > 3 {
            return Err(DAMAGED);
        }
        components.push(Component { id: c[0], h, v, quant, blocks: (0, 0), stride: 0, plane: Vec::new(), done: false });
    }
    let hmax = components.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = components.iter().map(|c| c.v).max().unwrap_or(1);
    // Enough pixels from the DC alone, or too many for a full decode, or progressive.
    let dc_only = progressive || width.max(height) / 8 >= max || u64::from(width) * u64::from(height) > MAX_FULL;
    let mut f = Frame { width, height, progressive, components, max: (hmax, vmax), dc_only };
    let (mx, my) = f.mcus();
    let side = f.block();
    for c in &mut f.components {
        c.blocks = ((width * c.h).div_ceil(hmax).div_ceil(8), (height * c.v).div_ceil(vmax).div_ceil(8));
        c.stride = mx * c.h;
        let samples = u64::from(mx * c.h * side) * u64::from(my * c.v * side);
        if samples > 2 * crate::MAX_PIXELS {
            return Err(ThumbError::TooLarge);
        }
        c.plane = vec![128; samples as usize];
    }
    Ok(f)
}

struct Tables {
    quant: [[u16; 64]; 4],
    dc: [Huffman; 4],
    ac: [Huffman; 4],
    restart: u32,
}

/// The inverse DCT of one block, level-shifted and clamped.
fn idct(coef: &[i32; 64], cos: &[[f32; 8]; 8], out: &mut [u8; 64]) {
    let mut rows = [0f32; 64];
    for v in 0..8 {
        let line = &coef[v * 8..v * 8 + 8];
        for x in 0..8 {
            rows[v * 8 + x] = (0..8).map(|u| cos[x][u] * line[u] as f32).sum();
        }
    }
    for x in 0..8 {
        for y in 0..8 {
            let s: f32 = (0..8).map(|v| cos[y][v] * rows[v * 8 + x]).sum();
            out[y * 8 + x] = (s + 128.5).clamp(0.0, 255.0) as u8;
        }
    }
}

fn cosines() -> [[f32; 8]; 8] {
    let mut t = [[0f32; 8]; 8];
    for (x, row) in t.iter_mut().enumerate() {
        for (u, v) in row.iter_mut().enumerate() {
            let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *v = 0.5 * c * (((2 * x + 1) * u) as f32 * std::f32::consts::PI / 16.0).cos();
        }
    }
    t
}

/// One scan. Returns where its data ended.
fn scan(f: &mut Frame, t: &Tables, header: &[u8], data: &[u8]) -> Result<usize, ThumbError> {
    let n = usize::from(*header.first().ok_or(DAMAGED)?);
    let spec = header.get(1..1 + 2 * n).ok_or(DAMAGED)?;
    let tail = header.get(1 + 2 * n..4 + 2 * n).ok_or(DAMAGED)?;
    let (start, high, low) = (tail[0], tail[2] >> 4, tail[2] & 15);
    let mut in_scan = Vec::new();
    for s in spec.chunks_exact(2) {
        let index = f.components.iter().position(|c| c.id == s[0]).ok_or(DAMAGED)?;
        let (dc, ac) = (usize::from(s[1] >> 4), usize::from(s[1] & 15));
        if dc > 3 || ac > 3 {
            return Err(DAMAGED);
        }
        in_scan.push((index, dc, ac));
    }
    // A progressive file: only the first DC scan of each component is of use here.
    if f.progressive && (start != 0 || high != 0) || in_scan.is_empty() {
        return Ok(0);
    }
    if low > 13 {
        return Err(DAMAGED);
    }
    for &(_, dc, ac) in &in_scan {
        if !t.dc[dc].defined || !f.progressive && !t.ac[ac].defined {
            return Err(DAMAGED);
        }
    }
    let interleaved = in_scan.len() > 1;
    let (across, down) = if interleaved { f.mcus() } else { f.components[in_scan[0].0].blocks };
    let cos = cosines();
    let side = f.block();
    let mut bits = Bits { data, at: 0, buffer: 0, have: 0 };
    let mut predictors = [0i32; 4];
    let mut count = 0u32;
    for my in 0..down {
        for mx in 0..across {
            if t.restart > 0 && count > 0 && count.is_multiple_of(t.restart) {
                bits.restart()?;
                predictors = [0; 4];
            }
            count += 1;
            for &(index, dc, ac) in &in_scan {
                let c = &mut f.components[index];
                let (bw, bh) = if interleaved { (c.h, c.v) } else { (1, 1) };
                for by in 0..bh {
                    for bx in 0..bw {
                        let q = &t.quant[c.quant];
                        let size = bits.symbol(&t.dc[dc])?;
                        predictors[index] = predictors[index].saturating_add(bits.value(size)?).clamp(-(1 << 20), 1 << 20);
                        let mut coef = [0i32; 64];
                        coef[0] = predictors[index].saturating_mul(i32::from(q[0])).saturating_mul(1 << low).clamp(-(1 << 24), 1 << 24);
                        if !f.progressive {
                            let mut k = 1;
                            while k < 64 {
                                let rs = bits.symbol(&t.ac[ac])?;
                                let (run, size) = (usize::from(rs >> 4), rs & 15);
                                if size == 0 {
                                    if run != 15 {
                                        break;
                                    }
                                    k += 16;
                                    continue;
                                }
                                k += run;
                                if k > 63 {
                                    return Err(DAMAGED);
                                }
                                let v = bits.value(size)?;
                                coef[ZIGZAG[k]] = v.saturating_mul(i32::from(q[k])).clamp(-(1 << 24), 1 << 24);
                                k += 1;
                            }
                        }
                        let x = if interleaved { mx * c.h + bx } else { mx };
                        let y = if interleaved { my * c.v + by } else { my };
                        let width = (c.stride * side) as usize;
                        if side == 1 {
                            c.plane[y as usize * width + x as usize] = (coef[0] / 8 + 128).clamp(0, 255) as u8;
                        } else {
                            let mut block = [0u8; 64];
                            idct(&coef, &cos, &mut block);
                            for row in 0..8 {
                                let at = (y as usize * 8 + row) * width + x as usize * 8;
                                c.plane[at..at + 8].copy_from_slice(&block[row * 8..row * 8 + 8]);
                            }
                        }
                    }
                }
            }
        }
    }
    for &(index, ..) in &in_scan {
        f.components[index].done = true;
    }
    Ok(bits.at)
}

/// The planes as an RGBA picture, chroma taken from the nearest sample.
fn compose(f: &Frame, rgb: bool, max: u32) -> Thumb {
    let (w, h) = if f.dc_only { (f.width.div_ceil(8), f.height.div_ceil(8)) } else { (f.width, f.height) };
    let side = f.block();
    let sample = |c: &Component, x: u32, y: u32| c.plane[((y * c.v / f.max.1) * c.stride * side + x * c.h / f.max.0) as usize];
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            let px = match f.components.as_slice() {
                [g] => {
                    let v = sample(g, x, y);
                    [v, v, v, 255]
                }
                [a, b, c] => {
                    let (a, b, c) = (sample(a, x, y), sample(b, x, y), sample(c, x, y));
                    if rgb {
                        [a, b, c, 255]
                    } else {
                        let (y_, cb, cr) = (f32::from(a), f32::from(b) - 128.0, f32::from(c) - 128.0);
                        let clamp = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u8;
                        [clamp(y_ + 1.402 * cr), clamp(y_ - 0.344_136 * cb - 0.714_136 * cr), clamp(y_ + 1.772 * cb), 255]
                    }
                }
                _ => [0, 0, 0, 255],
            };
            out.extend_from_slice(&px);
        }
    }
    scale(w, h, &out, max)
}

pub(crate) fn decode(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let mut t = Tables { quant: [[1; 64]; 4], dc: Default::default(), ac: Default::default(), restart: 0 };
    let mut f: Option<Frame> = None;
    let mut rgb = false;
    let mut at = 2;
    let mut scans = 0;
    loop {
        // To the next marker: `FF xx` with xx neither stuffing, fill nor restart.
        while at + 1 < bytes.len() && !(bytes[at] == 0xff && !matches!(bytes[at + 1], 0x00 | 0xff | 0xd0..=0xd7)) {
            at += 1;
        }
        let Some(&marker) = bytes.get(at + 1) else { break };
        at += 2;
        if marker == 0xd9 {
            break;
        }
        let len = bytes.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]]))).ok_or(DAMAGED)?;
        let data = bytes.get(at + 2..at + len.max(2)).ok_or(DAMAGED)?;
        at += len.max(2);
        match marker {
            0xc0..=0xc2 => {
                if f.is_some() {
                    return Err(DAMAGED);
                }
                f = Some(frame(data, marker == 0xc2, max)?);
            }
            // Lossless, differential and arithmetic coding.
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return Err(ThumbError::Unsupported),
            0xc4 => {
                let mut rest = data;
                while rest.len() >= 17 {
                    let (class, id) = (rest[0] >> 4, usize::from(rest[0] & 15));
                    let counts = &rest[1..17];
                    let n: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    let values = rest.get(17..17 + n).ok_or(DAMAGED)?;
                    if class > 1 || id > 3 || n > 256 {
                        return Err(DAMAGED);
                    }
                    let table = Huffman::new(counts, values)?;
                    if class == 0 {
                        t.dc[id] = table
                    } else {
                        t.ac[id] = table
                    }
                    rest = &rest[17 + n..];
                }
            }
            0xdb => {
                let mut rest = data;
                while !rest.is_empty() {
                    let (wide, id) = (rest[0] >> 4, usize::from(rest[0] & 15));
                    let n = if wide == 0 { 64 } else { 128 };
                    let values = rest.get(1..1 + n).ok_or(DAMAGED)?;
                    if wide > 1 || id > 3 {
                        return Err(DAMAGED);
                    }
                    for (i, q) in t.quant[id].iter_mut().enumerate() {
                        *q = if wide == 0 { u16::from(values[i]) } else { u16::from_be_bytes([values[2 * i], values[2 * i + 1]]) };
                    }
                    rest = &rest[1 + n..];
                }
            }
            0xdd if data.len() >= 2 => t.restart = u32::from(u16::from_be_bytes([data[0], data[1]])),
            0xee if data.len() >= 12 && data.starts_with(b"Adobe") => rgb = data[11] == 0,
            0xda => {
                let frame = f.as_mut().ok_or(DAMAGED)?;
                scans += 1;
                if scans > 64 {
                    return Err(DAMAGED);
                }
                at += scan(frame, &t, data, bytes.get(at..).ok_or(DAMAGED)?)?;
                if frame.components.iter().all(|c| c.done) {
                    break;
                }
            }
            _ => {}
        }
    }
    let f = f.ok_or(DAMAGED)?;
    if !f.components.iter().all(|c| c.done) {
        return Err(DAMAGED);
    }
    Ok(compose(&f, rgb, max))
}
