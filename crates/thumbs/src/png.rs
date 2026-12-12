//! PNG: every colour type and bit depth, Adam7, palette and colour-key transparency. Chunk
//! CRCs are not checked (a thumbnail of a slightly damaged file is fine).

use std::io::Read;

use flate2::read::ZlibDecoder;

use crate::scale::{Scaler, scale};
use crate::{Thumb, ThumbError, check_size};

pub(crate) const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
/// An interlaced picture is held whole.
const MAX_INTERLACED: u64 = 8_000_000;
const DAMAGED: ThumbError = ThumbError::Damaged("png");

struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    interlaced: bool,
}

impl Header {
    fn channels(&self) -> usize {
        match self.color {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }

    fn row_bytes(&self, width: u32) -> usize {
        (width as usize * self.channels() * usize::from(self.depth)).div_ceil(8)
    }
}

struct Colors {
    palette: Vec<[u8; 4]>,
    /// The transparent grey or RGB value (raw samples).
    key: Option<[u16; 3]>,
}

pub(crate) fn decode(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let mut header = None;
    let mut colors = Colors { palette: Vec::new(), key: None };
    let mut idat = Vec::new();
    let mut rest = &bytes[SIGNATURE.len()..];
    while rest.len() >= 8 {
        let len = u32::from_be_bytes(rest[..4].try_into().map_err(|_| DAMAGED)?) as usize;
        let kind = &rest[4..8];
        let data = rest.get(8..8usize.checked_add(len).ok_or(DAMAGED)?).ok_or(DAMAGED)?;
        match kind {
            b"IHDR" => {
                if data.len() != 13 || header.is_some() {
                    return Err(DAMAGED);
                }
                let h = Header {
                    width: u32::from_be_bytes([data[0], data[1], data[2], data[3]]),
                    height: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
                    depth: data[8],
                    color: data[9],
                    interlaced: data[12] == 1,
                };
                check_size(h.width, h.height)?;
                let ok = match h.color {
                    0 => matches!(h.depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(h.depth, 1 | 2 | 4 | 8),
                    2 | 4 | 6 => matches!(h.depth, 8 | 16),
                    _ => false,
                };
                if !ok || data[10] != 0 || data[11] != 0 || data[12] > 1 {
                    return Err(DAMAGED);
                }
                header = Some(h);
            }
            b"PLTE" => colors.palette = data.chunks_exact(3).take(256).map(|c| [c[0], c[1], c[2], 255]).collect(),
            b"tRNS" => match header.as_ref().map(|h| h.color) {
                Some(3) => {
                    for (entry, &a) in colors.palette.iter_mut().zip(data) {
                        entry[3] = a;
                    }
                }
                Some(0) if data.len() >= 2 => {
                    let g = u16::from_be_bytes([data[0], data[1]]);
                    colors.key = Some([g, g, g]);
                }
                Some(2) if data.len() >= 6 => {
                    let v = |i: usize| u16::from_be_bytes([data[i], data[i + 1]]);
                    colors.key = Some([v(0), v(2), v(4)]);
                }
                _ => {}
            },
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        rest = rest.get(12 + len..).unwrap_or_default();
    }
    let h = header.ok_or(DAMAGED)?;
    if h.color == 3 && colors.palette.is_empty() {
        return Err(DAMAGED);
    }
    let mut stream = ZlibDecoder::new(idat.as_slice());
    if !h.interlaced {
        let mut scaler = Scaler::new(h.width, h.height, max);
        let mut out = vec![0; h.width as usize * 4];
        pass(&mut stream, &h, h.width, h.height, &colors, &mut out, |_, rgba| scaler.row(rgba))?;
        return Ok(scaler.finish());
    }
    if u64::from(h.width) * u64::from(h.height) > MAX_INTERLACED {
        return Err(ThumbError::TooLarge);
    }
    let w = h.width as usize;
    let mut full = vec![0; w * h.height as usize * 4];
    for (x0, y0, dx, dy) in [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] {
        let pw = h.width.saturating_sub(x0).div_ceil(dx);
        let ph = h.height.saturating_sub(y0).div_ceil(dy);
        if pw == 0 || ph == 0 {
            continue;
        }
        let mut out = vec![0; pw as usize * 4];
        pass(&mut stream, &h, pw, ph, &colors, &mut out, |y, rgba| {
            let line = (y0 + y * dy) as usize * w;
            for (i, px) in rgba.chunks_exact(4).enumerate() {
                let at = (line + x0 as usize + i * dx as usize) * 4;
                full[at..at + 4].copy_from_slice(px);
            }
        })?;
    }
    Ok(scale(h.width, h.height, &full, max))
}

/// Reads, unfilters and converts the rows of one image (or one Adam7 pass).
fn pass(
    stream: &mut impl Read,
    h: &Header,
    width: u32,
    height: u32,
    colors: &Colors,
    out: &mut [u8],
    mut emit: impl FnMut(u32, &[u8]),
) -> Result<(), ThumbError> {
    let n = h.row_bytes(width);
    let bpp = (h.channels() * usize::from(h.depth)).div_ceil(8);
    let (mut row, mut above) = (vec![0u8; n], vec![0u8; n]);
    for y in 0..height {
        let mut filter = [0u8];
        stream.read_exact(&mut filter).map_err(|_| DAMAGED)?;
        stream.read_exact(&mut row).map_err(|_| DAMAGED)?;
        unfilter(filter[0], &mut row, &above, bpp)?;
        convert(h, &row, colors, out);
        emit(y, out);
        std::mem::swap(&mut row, &mut above);
    }
    Ok(())
}

fn unfilter(filter: u8, row: &mut [u8], above: &[u8], bpp: usize) -> Result<(), ThumbError> {
    for i in 0..row.len() {
        let a = if i >= bpp { row[i - bpp] } else { 0 };
        let b = above[i];
        let c = if i >= bpp { above[i - bpp] } else { 0 };
        let predicted = match filter {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            4 => {
                let p = i16::from(a) + i16::from(b) - i16::from(c);
                let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
                if pa <= pb && pa <= pc {
                    a
                } else if pb <= pc {
                    b
                } else {
                    c
                }
            }
            _ => return Err(DAMAGED),
        };
        row[i] = row[i].wrapping_add(predicted);
    }
    Ok(())
}

/// One unfiltered row to RGBA8.
fn convert(h: &Header, row: &[u8], colors: &Colors, out: &mut [u8]) {
    let depth = usize::from(h.depth);
    // Sample `i` of the row, as stored (16-bit big endian, or packed from the high bits).
    let sample = |i: usize| -> u16 {
        match depth {
            8 => u16::from(row[i]),
            16 => u16::from_be_bytes([row[2 * i], row[2 * i + 1]]),
            _ => {
                let bit = i * depth;
                u16::from((row[bit / 8] >> (8 - depth - bit % 8)) & ((1 << depth) - 1))
            }
        }
    };
    let byte = |v: u16| -> u8 {
        match depth {
            16 => (v >> 8) as u8,
            8 => v as u8,
            _ => (v * 255 / ((1 << depth) - 1)) as u8,
        }
    };
    let channels = h.channels();
    for (x, px) in out.chunks_exact_mut(4).enumerate() {
        let s = |c: usize| sample(x * channels + c);
        let rgba = match h.color {
            0 => {
                let g = s(0);
                let a = if colors.key.is_some_and(|k| k[0] == g) { 0 } else { 255 };
                [byte(g), byte(g), byte(g), a]
            }
            2 => {
                let v = [s(0), s(1), s(2)];
                let a = if colors.key == Some(v) { 0 } else { 255 };
                [byte(v[0]), byte(v[1]), byte(v[2]), a]
            }
            3 => colors.palette.get(usize::from(s(0))).copied().unwrap_or([0, 0, 0, 255]),
            4 => [byte(s(0)), byte(s(0)), byte(s(0)), byte(s(1))],
            _ => [byte(s(0)), byte(s(1)), byte(s(2)), byte(s(3))],
        };
        px.copy_from_slice(&rgba);
    }
}
