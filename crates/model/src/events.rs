//! Frontend-neutral decisions, progress and notices (FC-ARC-10 d): the engine raises them, any
//! frontend (GUI, TUI, CLI, MCP) only presents them and returns the answer.

use serde_json::{Value, json};

use crate::{ErrorCode, Location};

#[derive(Clone, PartialEq, Debug)]
pub struct DecisionOption {
    pub id: String,
    pub label: String,
}

impl DecisionOption {
    pub fn new(id: &str, label: &str) -> Self {
        DecisionOption { id: id.to_owned(), label: label.to_owned() }
    }
}

/// A question the engine needs answered (collision, confirmation, Open With…).
#[derive(Clone, PartialEq, Debug)]
pub struct DecisionRequest {
    pub id: u64,
    pub operation_id: Option<u64>,
    pub kind: String,
    pub message: String,
    pub subject: Option<Location>,
    pub options: Vec<DecisionOption>,
    /// Whether the answer may be applied to the rest of the batch.
    pub apply_to_rest: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DecisionResponse {
    pub request_id: u64,
    pub option: String,
    pub apply_to_rest: bool,
}

impl DecisionRequest {
    /// The answer is for this request, picks an offered option and asks for "apply to rest"
    /// only when the request offers it.
    pub fn accepts(&self, response: &DecisionResponse) -> bool {
        response.request_id == self.id
            && self.options.iter().any(|o| o.id == response.option)
            && (self.apply_to_rest || !response.apply_to_rest)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "operation_id": self.operation_id,
            "kind": self.kind,
            "message": self.message,
            "subject": self.subject.as_ref().map(Location::to_json),
            "options": self.options.iter().map(|o| json!({"id": o.id, "label": o.label})).collect::<Vec<_>>(),
            "apply_to_rest": self.apply_to_rest,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct ProgressEvent {
    pub operation_id: u64,
    pub done_bytes: u64,
    pub total_bytes: Option<u64>,
    pub done_items: u64,
    pub total_items: Option<u64>,
}

impl ProgressEvent {
    pub fn to_json(&self) -> Value {
        json!({
            "operation_id": self.operation_id,
            "done_bytes": self.done_bytes,
            "total_bytes": self.total_bytes,
            "done_items": self.done_items,
            "total_items": self.total_items,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notice {
    pub level: NoticeLevel,
    pub code: Option<ErrorCode>,
    pub message: String,
}

impl Notice {
    pub fn to_json(&self) -> Value {
        let level = match self.level {
            NoticeLevel::Info => "info",
            NoticeLevel::Warning => "warning",
            NoticeLevel::Error => "error",
        };
        json!({"level": level, "code": self.code.map(ErrorCode::as_str), "message": self.message})
    }
}
