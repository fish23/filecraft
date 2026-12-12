//! Pictures and Quick View (FC-VIEW-01/04, FC-VWR-01), the same for every frontend.

use std::sync::Arc;

use filecraft_model::Entry;
pub use filecraft_thumbs::Thumb;

use crate::state::Frontend;
use crate::viewer::Viewer;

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
}

/// What Quick View shows.
pub struct Preview {
    pub title: String,
    /// Size and date, or the kind.
    pub info: String,
    pub content: PreviewContent,
}

impl Frontend {
    pub fn picture(&mut self, _side: usize, _entry: &Entry, _max: u32) -> Picture {
        Picture::None
    }

    /// Hands the pictures asked for during this frame to the worker.
    pub fn flush_pictures(&mut self) {}

    /// Memory held by decoded pictures.
    pub fn picture_bytes(&self) -> usize {
        0
    }

    /// The panel that draws the preview instead of its list.
    pub fn quick_view_side(&self) -> Option<usize> {
        None
    }

    pub fn preview(&self) -> Option<&Preview> {
        None
    }
}
