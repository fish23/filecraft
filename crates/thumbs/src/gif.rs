//! GIF: the first frame on its logical screen, interlaced or not, with transparency; for the
//! picture viewer every frame of an animation, composed on the screen with its disposal and
//! delay (D-42 c).

use crate::picture::{Frame, MAX_ANIMATION_BYTES, Picture};
use crate::scale::scale;
use crate::{Thumb, ThumbError, check_size};

const DAMAGED: ThumbError = ThumbError::Damaged("gif");
/// The canvas is held whole.
const MAX_CANVAS: u64 = 16_000_000;

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ThumbError> {
        if self.0.len() < n {
            return Err(DAMAGED);
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, ThumbError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ThumbError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// The data sub-blocks up to the empty one, joined.
    fn blocks(&mut self) -> Result<Vec<u8>, ThumbError> {
        let mut out = Vec::new();
        loop {
            let n = self.u8()?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(self.take(usize::from(n))?);
        }
    }
}

fn table(b: &mut Bytes, flags: u8) -> Result<Vec<[u8; 3]>, ThumbError> {
    let n = 2usize << (flags & 7);
    Ok(b.take(n * 3)?.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect())
}

pub(crate) fn decode(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let mut b = Bytes(&bytes[6..]);
    let (width, height, flags) = (u32::from(b.u16()?), u32::from(b.u16()?), b.u8()?);
    b.take(2)?;
    check_size(width, height)?;
    if u64::from(width) * u64::from(height) > MAX_CANVAS {
        return Err(ThumbError::TooLarge);
    }
    let global = if flags & 0x80 != 0 { table(&mut b, flags)? } else { Vec::new() };
    let mut transparent = None;
    loop {
        match b.u8()? {
            0x21 => {
                let label = b.u8()?;
                let data = b.blocks()?;
                if label == 0xf9 && data.len() >= 4 {
                    transparent = (data[0] & 1 != 0).then_some(data[3]);
                }
            }
            0x2c => break,
            _ => return Err(DAMAGED),
        }
    }
    let (left, top, fw, fh, fflags) = (u32::from(b.u16()?), u32::from(b.u16()?), u32::from(b.u16()?), u32::from(b.u16()?), b.u8()?);
    check_size(fw, fh)?;
    if u64::from(fw) * u64::from(fh) > MAX_CANVAS {
        return Err(ThumbError::TooLarge);
    }
    let local = if fflags & 0x80 != 0 { Some(table(&mut b, fflags)?) } else { None };
    let palette = local.as_ref().unwrap_or(&global);
    let min = b.u8()?;
    let indices = lzw(&b.blocks()?, min, fw as usize * fh as usize)?;
    let mut canvas = vec![0u8; width as usize * height as usize * 4];
    // Interlaced frames store every 8th, 8th, 4th, 2nd row in four passes.
    let rows: Vec<u32> = if fflags & 0x40 != 0 {
        [(0, 8), (4, 8), (2, 4), (1, 2)].into_iter().flat_map(|(from, step)| (from..fh).step_by(step)).collect()
    } else {
        (0..fh).collect()
    };
    for (line, y) in indices.chunks(fw as usize).zip(rows) {
        for (x, &i) in line.iter().enumerate() {
            let (cx, cy) = (left + x as u32, top + y);
            if cx >= width || cy >= height || Some(i) == transparent {
                continue;
            }
            let [r, g, bl] = palette.get(usize::from(i)).copied().unwrap_or_default();
            let at = (cy as usize * width as usize + cx as usize) * 4;
            canvas[at..at + 4].copy_from_slice(&[r, g, bl, 255]);
        }
    }
    Ok(scale(width, height, &canvas, max))
}

/// Every frame of a GIF on its logical screen. A file cut after its first frame keeps the
/// frames before the cut; one cut before is damaged.
pub(crate) fn frames(bytes: &[u8]) -> Result<Picture, ThumbError> {
    let mut b = Bytes(bytes.get(6..).ok_or(DAMAGED)?);
    let (width, height, flags) = (u32::from(b.u16()?), u32::from(b.u16()?), b.u8()?);
    b.take(2)?;
    check_size(width, height)?;
    if u64::from(width) * u64::from(height) > MAX_CANVAS {
        return Err(ThumbError::TooLarge);
    }
    let global = if flags & 0x80 != 0 { table(&mut b, flags)? } else { Vec::new() };
    let size = width as usize * height as usize * 4;
    let mut canvas = vec![0u8; size];
    let mut frames: Vec<Frame> = Vec::new();
    let (mut transparent, mut delay, mut disposal) = (None, 0u32, 0u8);
    let result = (|| -> Result<(), ThumbError> {
        loop {
            match b.u8()? {
                0x21 => {
                    let label = b.u8()?;
                    let data = b.blocks()?;
                    if label == 0xf9 && data.len() >= 4 {
                        transparent = (data[0] & 1 != 0).then_some(data[3]);
                        disposal = (data[0] >> 2) & 7;
                        delay = u32::from(u16::from_le_bytes([data[1], data[2]])) * 10;
                    }
                }
                0x2c => {
                    let (left, top, fw, fh, fflags) = (u32::from(b.u16()?), u32::from(b.u16()?), u32::from(b.u16()?), u32::from(b.u16()?), b.u8()?);
                    check_size(fw, fh)?;
                    if u64::from(fw) * u64::from(fh) > MAX_CANVAS {
                        return Err(ThumbError::TooLarge);
                    }
                    let local = if fflags & 0x80 != 0 { Some(table(&mut b, fflags)?) } else { None };
                    let palette = local.as_ref().unwrap_or(&global);
                    let min = b.u8()?;
                    let indices = lzw(&b.blocks()?, min, fw as usize * fh as usize)?;
                    let before = (disposal == 3).then(|| canvas.clone());
                    let rows: Vec<u32> = if fflags & 0x40 != 0 {
                        [(0, 8), (4, 8), (2, 4), (1, 2)].into_iter().flat_map(|(from, step)| (from..fh).step_by(step)).collect()
                    } else {
                        (0..fh).collect()
                    };
                    for (line, y) in indices.chunks(fw as usize).zip(rows) {
                        for (x, &i) in line.iter().enumerate() {
                            let (cx, cy) = (left + x as u32, top + y);
                            if cx >= width || cy >= height || Some(i) == transparent {
                                continue;
                            }
                            let [r, g, bl] = palette.get(usize::from(i)).copied().unwrap_or_default();
                            let at = (cy as usize * width as usize + cx as usize) * 4;
                            canvas[at..at + 4].copy_from_slice(&[r, g, bl, 255]);
                        }
                    }
                    frames.push(Frame { rgba: canvas.clone(), delay_ms: delay });
                    if (frames.len() + 1) * size > MAX_ANIMATION_BYTES {
                        return Ok(());
                    }
                    match disposal {
                        // Restore to background: the frame's rectangle becomes clear.
                        2 => {
                            for y in top..(top + fh).min(height) {
                                for x in left..(left + fw).min(width) {
                                    let at = (y as usize * width as usize + x as usize) * 4;
                                    canvas[at..at + 4].fill(0);
                                }
                            }
                        }
                        3 => {
                            if let Some(before) = before {
                                canvas = before;
                            }
                        }
                        _ => {}
                    }
                    (transparent, delay, disposal) = (None, 0, 0);
                }
                0x3b => return Ok(()),
                _ => return Err(DAMAGED),
            }
        }
    })();
    match result {
        Err(e) if frames.is_empty() => Err(e),
        _ if frames.is_empty() => Err(DAMAGED),
        _ => {
            if frames.len() == 1 {
                frames[0].delay_ms = 0;
            }
            Ok(Picture { width, height, frames })
        }
    }
}

/// GIF's variable-width LZW; exactly `expected` indices.
fn lzw(data: &[u8], min: u8, expected: usize) -> Result<Vec<u8>, ThumbError> {
    if !(2..=8).contains(&min) {
        return Err(DAMAGED);
    }
    let clear = 1u16 << min;
    let end = clear + 1;
    let mut prefix = [0u16; 4096];
    let mut suffix = [0u8; 4096];
    let mut stack = Vec::with_capacity(4096);
    let mut out = Vec::with_capacity(expected);
    let (mut next, mut width, mut previous, mut first) = (end + 1, u32::from(min) + 1, None::<u16>, 0u8);
    let (mut buffer, mut have, mut input) = (0u32, 0u32, data.iter());
    while out.len() < expected {
        while have < width {
            buffer |= u32::from(*input.next().ok_or(DAMAGED)?) << have;
            have += 8;
        }
        let code = (buffer & ((1 << width) - 1)) as u16;
        buffer >>= width;
        have -= width;
        if code == clear {
            (next, width, previous) = (end + 1, u32::from(min) + 1, None);
            continue;
        }
        if code == end {
            break;
        }
        let mut walk = code;
        if let Some(prev) = previous {
            if code > next {
                return Err(DAMAGED);
            }
            // The code about to be defined: the previous string plus its own first byte.
            if code == next {
                stack.push(first);
                walk = prev;
            }
        } else if code >= clear {
            return Err(DAMAGED);
        }
        while walk > end {
            stack.push(suffix[usize::from(walk)]);
            walk = prefix[usize::from(walk)];
            if stack.len() > 4096 {
                return Err(DAMAGED);
            }
        }
        first = walk as u8;
        out.push(first);
        while let Some(byte) = stack.pop() {
            out.push(byte);
        }
        if let Some(prev) = previous
            && next < 4096
        {
            prefix[usize::from(next)] = prev;
            suffix[usize::from(next)] = first;
            next += 1;
            if u32::from(next) == 1 << width && width < 12 {
                width += 1;
            }
        }
        previous = Some(code);
    }
    if out.len() < expected {
        return Err(DAMAGED);
    }
    out.truncate(expected);
    Ok(out)
}
