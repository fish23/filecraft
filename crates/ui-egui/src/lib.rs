//! egui frontend and desktop host for FileCraft (FC.04, M1).
//!
//! [`app::App`] is presentation state over the engine; [`host::run`] puts it in a winit
//! window with the GL renderer or the CPU fallback (D-13, FC-UX-06).

pub mod app;
pub mod host;
mod term;

pub use app::{App, Dialog, ViewMode};
pub use host::{HostOptions, HostReport, Renderer, run};
pub use theme::ModePref;
pub mod icons;
pub mod theme;
