//! Frontend-neutral command engine (SPEC §11, FC-ARC-10): the command catalog, policy from the
//! context, engine-owned session state and view logic. No GUI, renderer or windowing code.

pub mod access;
mod catalog;
mod context;
mod engine;
mod extract;
pub mod launch;
mod listing;
mod measure;
mod queue;
mod session;
pub mod settings;
mod sorting;
pub mod theme;

pub use session::view_builds;
mod theme_store;
mod themes;
mod view;

pub use catalog::{CommandSpec, Scope, catalog};
pub use context::{Context, GitSetup};
pub use engine::commands::UiRequest;
pub use engine::keymap::KeymapDefaults;
pub use engine::review::ReviewReady;
pub use engine::sandbox::{ReviewChange, ReviewChanges};
pub use engine::{Engine, WindowReader, default_terminal_editor, join_command, split_command};
pub use filecraft_platform::log::Level as LogLevel;
pub use measure::{Measure, Measured};
pub use session::{Entries, PARENT_ROW, Panel, Rows, Session, Side, Tab, is_parent_row};
pub use theme::Theme;
pub use view::{
    COLOR_NAMES, COLUMN_KEYS, COLUMN_WIDTH, Column, Filter, FilterKind, SortKey, SortSpec, ViewMode, color_of, default_color_rules, default_columns,
    natural_cmp, sort_entries,
};

/// Whether Enter opens a file of this name as an archive (ZIP, TAR, TAR.GZ).
pub fn archive_format(name: &[u8]) -> bool {
    filecraft_vfs::archive_format(name).is_some()
}

pub use filecraft_serve::host_port;
