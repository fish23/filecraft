//! Frontend-neutral command engine (SPEC §11, FC-ARC-10): the command catalog, policy from the
//! context, engine-owned session state and view logic. No GUI, renderer or windowing code.

mod catalog;
mod context;
mod engine;
mod listing;
mod queue;
mod session;
mod view;

pub use catalog::{CommandSpec, Scope, catalog};
pub use context::Context;
pub use engine::Engine;
pub use session::{Panel, Session, Side, Tab};
pub use view::{SortKey, SortSpec, natural_cmp, sort_entries};
