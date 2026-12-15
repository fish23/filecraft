//! Whole pictures for the F3 picture viewer (D-42 c): full size, every frame of an animation.
//! PNG, BMP and PNM by FileCraft's own decoders, GIF frames by [`crate::gif`], JPEG by
//! `zune-jpeg` (progressive too), WebP by `image-webp` (lossy, lossless, animated). Limits as
//! for thumbnails ([`crate::MAX_PIXELS`]); an animation stops at [`MAX_ANIMATION_BYTES`].

use crate::{MAX_PIXELS, ThumbError, bitmap, check_size, gif, png};

/// The decoded frames of one animation, at most.
pub const MAX_ANIMATION_BYTES: usize = 256 << 20;
/// The largest side a full picture keeps; larger ones are scaled down to it.
const FULL: u32 = 30_000;

/// One frame of a picture, 8-bit RGBA (not premultiplied), the size of the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub rgba: Vec<u8>,
    /// How long the frame shows in an animation (0 for a still picture).
    pub delay_ms: u32,
}

/// A decoded picture in full size; more than one frame is an animation that loops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Frame>,
}

fn still(t: crate::Thumb) -> Picture {
    Picture { width: t.width, height: t.height, frames: vec![Frame { rgba: t.rgba, delay_ms: 0 }] }
}

/// Decodes a whole picture. The format is told by the content.
pub fn decode_picture(bytes: &[u8]) -> Result<Picture, ThumbError> {
    if bytes.starts_with(&png::SIGNATURE) {
        png::decode(bytes, FULL).map(still)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg(bytes)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        gif::frames(bytes)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        webp(bytes)
    } else if bytes.starts_with(b"BM") {
        bitmap::bmp(bytes, FULL).map(still)
    } else if bytes.starts_with(b"P5") || bytes.starts_with(b"P6") {
        bitmap::pnm(bytes, FULL).map(still)
    } else {
        Err(ThumbError::Unsupported)
    }
}

fn jpeg(bytes: &[u8]) -> Result<Picture, ThumbError> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    const DAMAGED: ThumbError = ThumbError::Damaged("jpeg");
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(crate::MAX_SIDE as usize)
        .set_max_height(crate::MAX_SIDE as usize);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    d.decode_headers().map_err(|_| DAMAGED)?;
    let info = d.info().ok_or(DAMAGED)?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    check_size(width, height)?;
    let rgba = d.decode().map_err(|_| DAMAGED)?;
    if rgba.len() != width as usize * height as usize * 4 {
        return Err(DAMAGED);
    }
    Ok(Picture { width, height, frames: vec![Frame { rgba, delay_ms: 0 }] })
}

fn webp(bytes: &[u8]) -> Result<Picture, ThumbError> {
    const DAMAGED: ThumbError = ThumbError::Damaged("webp");
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| DAMAGED)?;
    let (width, height) = d.dimensions();
    check_size(width, height)?;
    d.set_memory_limit(usize::try_from(MAX_PIXELS * 4).unwrap_or(usize::MAX));
    let alpha = d.has_alpha();
    let n = d.output_buffer_size().ok_or(ThumbError::TooLarge)?;
    let mut buf = vec![0u8; n];
    let rgba = |buf: &[u8]| -> Vec<u8> { if alpha { buf.to_vec() } else { buf.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect() } };
    if !d.is_animated() {
        d.read_image(&mut buf).map_err(|_| DAMAGED)?;
        return Ok(Picture { width, height, frames: vec![Frame { rgba: rgba(&buf), delay_ms: 0 }] });
    }
    let size = width as usize * height as usize * 4;
    let mut frames = Vec::new();
    loop {
        match d.read_frame(&mut buf) {
            Ok(delay_ms) => frames.push(Frame { rgba: rgba(&buf), delay_ms }),
            Err(image_webp::DecodingError::NoMoreFrames) => break,
            Err(_) if !frames.is_empty() => break,
            Err(_) => return Err(DAMAGED),
        }
        if (frames.len() + 1) * size > MAX_ANIMATION_BYTES {
            break;
        }
    }
    if frames.is_empty() {
        return Err(DAMAGED);
    }
    Ok(Picture { width, height, frames })
}
