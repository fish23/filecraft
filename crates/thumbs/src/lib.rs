//! Thumbnails (FC-VIEW-04, FC.10 step 3): bounded decoders for the common picture formats and
//! one background worker with a cache of limited size. Pictures are only read and decoded,
//! never executed, and a damaged or hostile file costs at most its own thumbnail.
//!
//! No image crate is vendored and a new dependency needs approval, so PNG (on the zlib already
//! in the graph), JPEG, GIF, BMP and PPM/PGM are decoded here. JPEG is read in full up to
//! [`jpeg`]'s limit; larger ones and progressive ones use the DC coefficients only (one pixel
//! per 8×8 block), which is what a thumbnail needs and costs a fraction of a full decode.

mod bitmap;
mod gif;
mod jpeg;
mod picture;
mod png;
mod scale;
mod worker;

pub use picture::{Frame, Picture, decode_picture};
pub use worker::{Loader, Request, State, Thumbnailer};

/// The largest file read for a thumbnail.
pub const MAX_INPUT: u64 = 32 << 20;
/// The most pixels a picture may declare.
pub const MAX_PIXELS: u64 = 40_000_000;
/// The longest side a picture may declare.
pub(crate) const MAX_SIDE: u32 = 30_000;

/// A decoded picture, scaled down, 8-bit RGBA (not premultiplied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbError {
    /// Not a format decoded here.
    Unsupported,
    /// The format is known, the content is not valid.
    Damaged(&'static str),
    /// Over [`MAX_PIXELS`] or the side limit.
    TooLarge,
}

/// Whether a file of this name gets a thumbnail.
pub fn is_picture(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ppm", "pgm"].iter().any(|e| ext.eq_ignore_ascii_case(e))
        }
        _ => false,
    }
}

/// Refuses dimensions before anything is allocated for them.
fn check_size(width: u32, height: u32) -> Result<(), ThumbError> {
    if width == 0 || height == 0 {
        return Err(ThumbError::Damaged("empty picture"));
    }
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ThumbError::TooLarge);
    }
    Ok(())
}

/// Decodes `bytes` and scales it to fit `max`×`max` (never up). The format is told by the
/// content, not by the name.
pub fn decode(bytes: &[u8], max: u32) -> Result<Thumb, ThumbError> {
    let max = max.clamp(1, 2048);
    if bytes.starts_with(&png::SIGNATURE) {
        png::decode(bytes, max)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg::decode(bytes, max)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        gif::decode(bytes, max)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        // D-42 c: WebP through `image-webp`, the first frame scaled like any other.
        let p = picture::decode_picture(bytes)?;
        let first = p.frames.into_iter().next().ok_or(ThumbError::Damaged("webp"))?;
        Ok(scale::scale(p.width, p.height, &first.rgba, max))
    } else if bytes.starts_with(b"BM") {
        bitmap::bmp(bytes, max)
    } else if bytes.starts_with(b"P5") || bytes.starts_with(b"P6") {
        bitmap::pnm(bytes, max)
    } else {
        Err(ThumbError::Unsupported)
    }
}
