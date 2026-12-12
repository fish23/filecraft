//! Thumbnails (FC-VIEW-04, FC.10 step 3): bounded decoders for the common picture formats and
//! one background worker with a cache of limited size. Pictures are only read and decoded,
//! never executed, and a damaged or hostile file costs at most its own thumbnail.

use std::sync::Arc;

/// The largest file read for a thumbnail.
pub const MAX_INPUT: u64 = 32 << 20;
/// The most pixels a picture may declare.
pub const MAX_PIXELS: u64 = 40_000_000;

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
    /// Over [`MAX_PIXELS`] or a side over the limit.
    TooLarge,
}

/// Whether a file of this name gets a thumbnail.
pub fn is_picture(_name: &str) -> bool {
    false
}

/// Decodes `bytes` and scales it to fit `max`×`max` (never up).
pub fn decode(_bytes: &[u8], _max: u32) -> Result<Thumb, ThumbError> {
    Err(ThumbError::Unsupported)
}

/// Reads the file's bytes, on the worker thread.
pub type Loader = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;

pub struct Request {
    /// Identity of the content (location, size, time): a changed file has a new key.
    pub key: String,
    pub max: u32,
    pub load: Loader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Pending,
    Ready(Arc<Thumb>),
    /// Not a picture after all, damaged, too large or unreadable; not tried again.
    Failed,
}

/// One worker thread, a queue of what is wanted now, a cache within a byte budget.
pub struct Thumbnailer {}

impl Thumbnailer {
    pub fn new(_budget: usize, _waker: Arc<dyn Fn() + Send + Sync>) -> Thumbnailer {
        Thumbnailer {}
    }

    /// Replaces what is wanted: listed in order of priority; whatever was queued and is not
    /// listed any more is dropped.
    pub fn want(&self, _requests: Vec<Request>) {}

    pub fn state(&self, _key: &str) -> Option<State> {
        None
    }

    /// Whether results arrived since the last call.
    pub fn poll(&self) -> bool {
        false
    }

    /// Something is queued or being decoded.
    pub fn busy(&self) -> bool {
        false
    }

    pub fn cached_bytes(&self) -> usize {
        0
    }
}
