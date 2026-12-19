//! Pictures and Quick View (FC-VIEW-01/04, FC-VWR-01), the same for every frontend.
//!
//! Pictures are read and decoded on one worker thread (`filecraft-thumbs`) and only for what a
//! frontend draws: during a frame it asks with [`Frontend::picture`], at the end of the frame
//! [`Frontend::flush_pictures`] hands that wish to the worker, so what scrolled away is dropped.
//! Quick View reads text through the F3 viewer (the same bounded window), one load at a time.

use std::sync::Arc;

use filecraft_engine::is_parent_row;
use filecraft_model::{Entry, EntryKind, Location};
pub use filecraft_thumbs::Thumb;
use filecraft_thumbs::{MAX_INPUT, Request, State, Thumbnailer, is_picture};

use crate::state::{Frontend, ViewMode, format_size, format_time_in};
use crate::viewer::Viewer;

/// Videos by their names; a picture of one comes from `ffmpeg` when there is one.
fn is_video(name: &str) -> bool {
    const VIDEOS: [&str; 12] = ["mp4", "m4v", "mkv", "webm", "avi", "mov", "mpg", "mpeg", "wmv", "flv", "ogv", "3gp"];
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && VIDEOS.iter().any(|v| ext.eq_ignore_ascii_case(v)))
}

/// Memory for decoded pictures (FC-VIEW-04).
const PICTURE_BUDGET: usize = 32 << 20;

/// What to draw for an entry's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// No picture: draw the file type icon.
    None,
    Pending,
    Ready(Arc<Thumb>),
}

pub enum PreviewContent {
    Directory,
    /// Drawn with [`Frontend::picture`] by a frontend that can.
    Picture(Entry),
    /// The internal viewer's text or hex window.
    Text(Viewer),
    /// A link or a special file: nothing is opened.
    Other,
}

/// What Quick View shows.
pub struct Preview {
    /// Which entry and which version of it.
    key: String,
    pub title: String,
    /// Size and date, or the kind.
    pub info: String,
    pub content: PreviewContent,
}

/// Which content an entry's picture or preview stands for: a changed file has a new one.
fn identity(loc: &Location, e: &Entry) -> String {
    format!("{loc:?} {:?} {:?} {:?}", e.kind, e.size, e.modified_ns)
}

/// The pictures of the frontend: the worker starts with the first one asked for.
#[derive(Default)]
pub(crate) struct Pictures {
    worker: Option<Thumbnailer>,
    wishes: Vec<Request>,
}

impl Pictures {
    pub(crate) fn poll(&self) -> bool {
        self.worker.as_ref().is_some_and(Thumbnailer::poll)
    }

    pub(crate) fn busy(&self) -> bool {
        self.worker.as_ref().is_some_and(Thumbnailer::busy)
    }
}

impl Frontend {
    /// The location of panel `side`'s entry `e`, when a picture of it may be made: a local (or
    /// sandbox) regular file of a picture type, in a session that shows previews.
    fn picture_location(&self, side: usize, e: &Entry) -> Option<Location> {
        if !self.previews || self.review().is_some() || e.kind != EntryKind::File || is_parent_row(&e.name) {
            return None;
        }
        let name = e.name.display_lossy();
        let video = is_video(&name) && self.engine().video_tool().is_some();
        if !video && (!is_picture(&name) || e.size.known().is_some_and(|n| n > MAX_INPUT)) {
            return None;
        }
        // Inside archives reading every picture would unpack the archive over and over.
        let dir = self.tab(side).location.as_ref().filter(|l| !matches!(l, Location::Archive { .. }))?;
        self.engine().child_location(dir, &e.name).ok()
    }

    /// The picture of `entry` of panel `side`, scaled to fit `max` pixels. Asking keeps it
    /// wanted for this frame.
    pub fn picture(&mut self, side: usize, entry: &Entry, max: u32) -> Picture {
        let Some(loc) = self.picture_location(side, entry) else { return Picture::None };
        let key = format!("{max} {}", identity(&loc, entry));
        let video = if is_video(&entry.name.display_lossy()) { self.engine().video_frame_task(&loc, max) } else { None };
        let read = self.engine().read_task(loc, MAX_INPUT);
        let waker = self.engine().waker_fn();
        let worker = self.pictures.worker.get_or_insert_with(|| Thumbnailer::new(PICTURE_BUDGET, waker));
        let state = worker.state(&key);
        if state == Some(State::Failed) {
            return Picture::None;
        }
        self.pictures.wishes.push(Request {
            key,
            max,
            load: Box::new(move || match video {
                Some(frame) => frame().map_err(|e| e.message),
                None => match read() {
                    Ok((bytes, false)) => Ok(bytes),
                    Ok(_) => Err("too large".into()),
                    Err(e) => Err(e.message),
                },
            }),
        });
        match state {
            Some(State::Ready(thumb)) => Picture::Ready(thumb),
            _ => Picture::Pending,
        }
    }

    /// Hands the pictures asked for during this frame to the worker; call it once per frame.
    pub fn flush_pictures(&mut self) {
        let wishes = std::mem::take(&mut self.pictures.wishes);
        if let Some(w) = &self.pictures.worker {
            w.want(wishes);
        }
    }

    /// Memory held by decoded pictures.
    pub fn picture_bytes(&self) -> usize {
        self.pictures.worker.as_ref().map_or(0, Thumbnailer::cached_bytes)
    }

    // --- Quick View ----------------------------------------------------------------------

    /// The panel that draws the preview instead of its list.
    pub fn quick_view_side(&self) -> Option<usize> {
        self.quick_view.then(|| 1 - self.active())
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// Scrolls the preview's text by `rows` (the mouse wheel; negative is up).
    pub fn preview_scroll(&mut self, rows: i64) {
        if let Some(Preview { content: PreviewContent::Text(v), .. }) = self.preview.as_mut() {
            let n = usize::try_from(rows.unsigned_abs()).unwrap_or(usize::MAX);
            if rows < 0 { v.up(n) } else { v.down(n) }
        }
    }

    pub(crate) fn preview_loading(&self) -> bool {
        matches!(&self.preview, Some(Preview { content: PreviewContent::Text(v), .. }) if v.loading())
    }

    pub(crate) fn poll_preview(&mut self) -> bool {
        match self.preview.as_mut() {
            Some(Preview { content: PreviewContent::Text(v), .. }) => v.poll(),
            _ => false,
        }
    }

    /// Makes the preview follow the cursor. While a window is being read nothing is replaced,
    /// so holding an arrow key never has more than one read in flight.
    pub(crate) fn preview_tick(&mut self) {
        if !self.quick_view {
            self.preview = None;
            return;
        }
        if self.preview_loading() {
            return;
        }
        let side = self.active();
        let target = self.cursor_entry().filter(|e| !is_parent_row(&e.name) && self.view_mode[side] != ViewMode::Tree).and_then(|e| {
            let dir = self.tab(side).location.as_ref()?;
            let loc = self.engine().child_location(dir, &e.name).ok()?;
            Some((e, loc))
        });
        let Some((e, loc)) = target else {
            self.preview = None;
            return;
        };
        let key = identity(&loc, &e);
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let title = e.name.display_lossy();
        let size = e.size.known().map(|n| format!("{} B", format_size(n)));
        let date = e.modified_ns.known().map(|t| format_time_in(t, self.time_zone()));
        let facts = [size, date].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (info, content) = match e.kind {
            EntryKind::Dir => ("directory".to_owned(), PreviewContent::Directory),
            EntryKind::File if self.picture_location(side, &e).is_some() => (facts, PreviewContent::Picture(e.clone())),
            EntryKind::File => {
                let size = e.size.known().or_else(|| self.engine().size_of(&loc));
                (facts, PreviewContent::Text(Viewer::new(title.clone(), size, self.engine().window_reader(loc))))
            }
            EntryKind::Symlink => ("symbolic link".to_owned(), PreviewContent::Other),
            _ => ("special file".to_owned(), PreviewContent::Other),
        };
        self.preview = Some(Preview { key, title, info, content });
    }
}
