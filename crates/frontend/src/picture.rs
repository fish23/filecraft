//! The picture viewer (D-42 c): F3 on a picture in a graphical frontend. The file is read and
//! decoded off the UI thread (in full size, every frame of an animation); the frontend draws the
//! current frame, larger pictures fitted to the window, smaller ones at 100 %. An animation
//! advances by the delays of its frames and loops.

use std::sync::{Arc, mpsc};

use FullPicture as Picture;
use filecraft_engine::WindowReader;
/// A decoded picture in full size with its frames (D-42 c).
pub use filecraft_thumbs::Picture as FullPicture;
use filecraft_thumbs::{ThumbError, decode_picture};

/// The largest picture file the viewer reads.
pub const MAX_FILE: u64 = 128 << 20;
/// What a frame without a delay shows for (as browsers do).
const DEFAULT_DELAY: u32 = 100;

type Loaded = Result<Picture, String>;

pub struct PictureView {
    pub title: String,
    pub error: Option<String>,
    picture: Option<Arc<Picture>>,
    pending: Option<mpsc::Receiver<Loaded>>,
    frame: usize,
    /// Milliseconds the current frame has shown.
    shown: u32,
}

fn read_all(reader: &WindowReader) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let (bytes, eof) = reader(out.len() as u64, 4 << 20).map_err(|e| e.message)?;
        out.extend_from_slice(&bytes);
        if out.len() as u64 > MAX_FILE {
            return Err(format!("the picture is larger than {} MiB", MAX_FILE >> 20));
        }
        if eof || bytes.is_empty() {
            return Ok(out);
        }
    }
}

fn describe(e: ThumbError) -> String {
    match e {
        ThumbError::Unsupported => "not a picture format the viewer reads (PNG, JPEG, GIF, WebP, BMP, PNM)".into(),
        ThumbError::Damaged(what) => format!("damaged {what} picture"),
        ThumbError::TooLarge => "the picture is too large to show".into(),
    }
}

impl PictureView {
    /// Starts reading and decoding through `reader`.
    pub fn new(title: String, reader: WindowReader) -> PictureView {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_all(&reader).and_then(|bytes| decode_picture(&bytes).map_err(describe)));
        });
        PictureView { title, error: None, picture: None, pending: Some(rx), frame: 0, shown: 0 }
    }

    /// Whether the picture is still being read or decoded.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Takes the decoded picture when it is there; returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else { return false };
        match rx.try_recv() {
            Ok(r) => {
                match r {
                    Ok(p) => self.picture = Some(Arc::new(p)),
                    Err(e) => self.error = Some(e),
                }
                self.pending = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.error = Some("the picture could not be read".into());
                self.pending = None;
                true
            }
        }
    }

    pub fn picture(&self) -> Option<&Arc<Picture>> {
        self.picture.as_ref()
    }

    /// Width and height once decoded.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.picture.as_ref().map(|p| (p.width, p.height))
    }

    /// The frame to show.
    pub fn frame(&self) -> usize {
        self.frame
    }

    /// How long the current frame shows; `None` for a still picture.
    pub fn delay_ms(&self) -> Option<u32> {
        let p = self.picture.as_ref()?;
        if p.frames.len() < 2 {
            return None;
        }
        Some(match p.frames[self.frame].delay_ms {
            0 => DEFAULT_DELAY,
            d => d,
        })
    }

    /// `ms` more milliseconds have passed; returns whether the frame changed.
    pub fn advance(&mut self, ms: u32) -> bool {
        let mut changed = false;
        self.shown = self.shown.saturating_add(ms);
        while let Some(delay) = self.delay_ms() {
            if self.shown < delay {
                break;
            }
            self.shown -= delay;
            let n = self.picture.as_ref().map_or(1, |p| p.frames.len());
            self.frame = (self.frame + 1) % n;
            changed = true;
        }
        changed
    }

    /// The scale a picture of `size` pixels shows at in `room`: fitted when larger, 100 % when
    /// it fits (never enlarged).
    pub fn scale_for(size: (u32, u32), room: (f32, f32)) -> f32 {
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        (room.0 / w).min(room.1 / h).min(1.0)
    }
}
