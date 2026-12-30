//! Frontend-neutral presentation layer (D-32 P8, FC-ARC-10).
//!
//! The GUI (`filecraft-ui-egui`) and the TUI (FC.06b) share this crate: one keymap, one set of
//! dialog and tool states, one way to turn a key or a menu item into engine commands. A frontend
//! only draws [`Frontend`]'s state and reports input through [`Input`]. No GUI or terminal
//! package may appear in this crate's dependency tree (`cargo xtask layers`).

pub mod cmdline;
pub mod full_disk;
pub mod git;
pub mod help;
pub mod keymap;
pub mod keys;
mod measure;
pub mod picture;
pub mod previews;
pub mod review;
pub mod settings_dialog;
pub mod split;
pub mod state;
pub mod terminal;
pub mod themes;
pub mod tree;
pub mod ui_request;
pub mod ux;
mod web;
pub use web::{WEB_OPTIONS, WEB_PORT_ROW, WEB_WARNING, WebRunning, web_notes};
pub mod viewer;

pub use cmdline::CommandLineView;
pub use filecraft_platform::TimeZone;
pub use help::{KEYS, KeySection};
pub use keys::{
    Action, Binding, Input, InputEvent, KEY_BAR, KEYMAP, Key, MENU, Mods, REVIEW_KEY_BAR, REVIEW_KEYMAP, ScriptInput, TERMINAL_KEY_BAR,
    action_from_id, action_id, chord_label, lookup, shortcut,
};
pub use picture::{FullPicture, PictureView};
pub use previews::{Picture, Preview, PreviewContent, Thumb};
pub use review::human_size;
pub use review::{Counts, Journal, Mark, Review, ReviewRow, Validation};
pub use state::{
    AccessRows, CASES, Dialog, Frontend, Hotlist, MultiRename, PAGE, ViewMode, Viewer, cell, column_label, fit_size, format_mode, format_size,
    format_time, format_time_in, is_archive, kind_label, side_name, split_ext, target,
};
pub use terminal::TermCode;
pub use themes::{EditRow, ThemeRow};
pub use tree::{TreeRow, TreeState};
pub use ux::{Crumb, ToolItem};
