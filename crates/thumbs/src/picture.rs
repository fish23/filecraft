//! Whole pictures for the F3 picture viewer (D-42 c).

use crate::ThumbError;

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

/// Decodes a whole picture. The format is told by the content.
pub fn decode_picture(bytes: &[u8]) -> Result<Picture, ThumbError> {
    let _ = bytes;
    Err(ThumbError::Unsupported)
}
