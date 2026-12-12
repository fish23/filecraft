//! FileCraft data model (SPEC §2): locations, entries, structured errors, command envelopes,
//! the operation automaton and frontend-neutral decisions/progress/notices (FC-ARC-10).
//!
//! The model is a leaf crate without platform code: native paths are kept as the platform's
//! encoded bytes ([`RawPath`]); conversion to and from OS strings lives in `filecraft-platform`.

mod entry;
mod envelope;
mod error;
mod events;
mod hex;
mod location;
mod opstate;
mod path;

pub use entry::{Entry, EntryKind, Field, FileIdentity};
pub use envelope::{CommandEnvelope, Limits, ResponseEnvelope, SCHEMA_VERSION, json_depth_exceeds};
pub use error::{ErrorCode, FcError};
pub use events::{DecisionOption, DecisionRequest, DecisionResponse, Notice, NoticeLevel, ProgressEvent};
pub use location::{GitLocation, GitMountId, Location, SandboxId, put_raw_field, raw_field};
pub use opstate::OpState;
pub use path::RawPath;
