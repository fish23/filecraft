//! Uncompressed bitmaps: BMP (1, 4, 8, 24, 32 bit) and binary PGM/PPM.

use crate::scale::Scaler;
use crate::{Thumb, ThumbError, check_size};

const BMP: ThumbError = ThumbError::Damaged("bmp");
const PNM: ThumbError = ThumbError::Damaged("pnm");

pub(crate) fn bmp(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(BMP);
    let (data, header) = (u32_at(10)? as usize, u32_at(14)? as usize);
    if header < 40 {
        return Err(ThumbError::Unsupported);
    }
    let width = u32::try_from(u32_at(18)? as i32).map_err(|_| BMP)?;
    let signed = u32_at(22)? as i32;
    let (height, top_down) = (signed.unsigned_abs(), signed < 0);
    check_size(width, height)?;
    let bits = (u32_at(28)? & 0xffff) as usize;
    let compression = u32_at(30)?;
    // BI_RGB, or BI_BITFIELDS with the usual BGRA layout.
    if !(compression == 0 || compression == 3 && bits == 32 && u32_at(54)? == 0x00ff_0000 && u32_at(62)? == 0xff) {
        return Err(ThumbError::Unsupported);
    }
    let palette: Vec<[u8; 4]> = if bits <= 8 {
        let used = u32_at(46)? as usize;
        let n = if used == 0 || used > 1 << bits { 1usize << bits } else { used };
        let at = header.checked_add(14).ok_or(BMP)?;
        bytes.get(at..at.checked_add(n * 4).ok_or(BMP)?).ok_or(BMP)?.chunks_exact(4).map(|c| [c[2], c[1], c[0], 255]).collect()
    } else {
        Vec::new()
    };
    if !matches!(bits, 1 | 4 | 8 | 24 | 32) {
        return Err(ThumbError::Unsupported);
    }
    let stride = (width as usize * bits).div_ceil(32) * 4;
    let pixels = bytes.get(data..).ok_or(BMP)?;
    if pixels.len() < stride * height as usize {
        return Err(BMP);
    }
    let mut scaler = Scaler::new(width, height, max);
    let mut out = vec![0u8; width as usize * 4];
    for y in 0..height as usize {
        let at = if top_down { y } else { height as usize - 1 - y } * stride;
        let row = &pixels[at..at + stride];
        for (x, px) in out.chunks_exact_mut(4).enumerate() {
            let rgba = match bits {
                24 => [row[x * 3 + 2], row[x * 3 + 1], row[x * 3], 255],
                32 => [row[x * 4 + 2], row[x * 4 + 1], row[x * 4], 255],
                _ => {
                    let bit = x * bits;
                    let i = (row[bit / 8] >> (8 - bits - bit % 8)) & (0xff >> (8 - bits));
                    palette.get(usize::from(i)).copied().unwrap_or([0, 0, 0, 255])
                }
            };
            px.copy_from_slice(&rgba);
        }
        scaler.row(&out);
    }
    Ok(scaler.finish())
}

pub(crate) fn pnm(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let color = bytes[1] == b'6';
    let mut at = 2;
    // Three numbers separated by white space and `#` comments.
    let mut number = || -> Result<u32, ThumbError> {
        loop {
            match bytes.get(at) {
                Some(b'#') => {
                    while bytes.get(at).is_some_and(|&c| c != b'\n') {
                        at += 1;
                    }
                }
                Some(c) if c.is_ascii_whitespace() => at += 1,
                _ => break,
            }
        }
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        std::str::from_utf8(&bytes[start..at]).ok().and_then(|s| s.parse().ok()).ok_or(PNM)
    };
    let (width, height, peak) = (number()?, number()?, number()?);
    check_size(width, height)?;
    if peak == 0 || peak > 255 {
        return Err(ThumbError::Unsupported);
    }
    let channels = if color { 3 } else { 1 };
    let row = width as usize * channels;
    // One white-space byte ends the header.
    let pixels = bytes.get(at + 1..).filter(|p| p.len() >= row * height as usize).ok_or(PNM)?;
    let mut scaler = Scaler::new(width, height, max);
    let mut out = vec![0u8; width as usize * 4];
    for line in pixels.chunks_exact(row).take(height as usize) {
        for (px, s) in out.chunks_exact_mut(4).zip(line.chunks_exact(channels)) {
            let v = |c: usize| (u32::from(s[c.min(channels - 1)]) * 255 / peak).min(255) as u8;
            px.copy_from_slice(&[v(0), v(1), v(2), 255]);
        }
        scaler.row(&out);
    }
    Ok(scaler.finish())
}
