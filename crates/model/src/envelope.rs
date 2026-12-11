//! Command and response envelopes (FC-MOD-04, §11.2) with input limits (FC-SEC-05).

use serde_json::{Value, json};

use crate::{ErrorCode, FcError};

pub const SCHEMA_VERSION: u64 = 1;

/// Input limits checked before and during parsing.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_request_bytes: usize,
    pub max_json_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_request_bytes: 1 << 20, max_json_depth: 32 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct CommandEnvelope {
    pub request_id: String,
    pub command: String,
    pub params: Value,
}

fn bad(msg: &str) -> FcError {
    FcError::new(ErrorCode::InvalidRequest, msg)
}

/// Maximum nesting of arrays/objects, computed without recursion and ignoring brackets inside
/// strings. Stops early once `limit` is passed. Adapters check whole inputs (a CLI script, an MCP
/// message) with it before the JSON parser runs (FC-SEC-05).
pub fn json_depth_exceeds(s: &str, limit: usize) -> bool {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for b in s.bytes() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

impl CommandEnvelope {
    /// Parses `{schema, request_id, command, params?}`. Size and depth are checked before the
    /// JSON parser runs; unknown top-level fields are rejected.
    pub fn parse(s: &str, limits: &Limits) -> Result<CommandEnvelope, FcError> {
        if s.len() > limits.max_request_bytes {
            return Err(FcError::new(ErrorCode::LimitExceeded, "request too large"));
        }
        if json_depth_exceeds(s, limits.max_json_depth) {
            return Err(FcError::new(ErrorCode::LimitExceeded, "request nested too deeply"));
        }
        let v: Value = serde_json::from_str(s).map_err(|_| bad("request is not valid JSON"))?;
        let obj = v.as_object().ok_or_else(|| bad("request is not an object"))?;
        if let Some(k) = obj.keys().find(|k| !["schema", "request_id", "command", "params"].contains(&k.as_str())) {
            return Err(bad(&format!("unexpected field {k}")));
        }
        if obj.get("schema").and_then(Value::as_u64) != Some(SCHEMA_VERSION) {
            return Err(bad("unsupported or missing schema"));
        }
        let request_id = obj.get("request_id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 128);
        let request_id = request_id.ok_or_else(|| bad("missing or invalid request_id"))?;
        let command = obj.get("command").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 128);
        let command = command.ok_or_else(|| bad("missing or invalid command"))?;
        let params = match obj.get("params") {
            None => json!({}),
            Some(p @ Value::Object(_)) => p.clone(),
            Some(_) => return Err(bad("params must be an object")),
        };
        Ok(CommandEnvelope { request_id: request_id.to_owned(), command: command.to_owned(), params })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum ResponseEnvelope {
    Ok { request_id: String, data: Value },
    Accepted { request_id: String, operation_id: u64 },
    Error { request_id: String, error: FcError },
}

impl ResponseEnvelope {
    pub fn ok(request_id: &str, data: Value) -> Self {
        ResponseEnvelope::Ok { request_id: request_id.to_owned(), data }
    }

    pub fn error(request_id: &str, error: FcError) -> Self {
        ResponseEnvelope::Error { request_id: request_id.to_owned(), error }
    }

    pub fn to_json(&self) -> Value {
        match self {
            ResponseEnvelope::Ok { request_id, data } => {
                json!({"schema": SCHEMA_VERSION, "request_id": request_id, "status": "ok", "data": data})
            }
            ResponseEnvelope::Accepted { request_id, operation_id } => json!({
                "schema": SCHEMA_VERSION, "request_id": request_id, "status": "accepted",
                "data": {"operation_id": operation_id}
            }),
            ResponseEnvelope::Error { request_id, error } => {
                json!({"schema": SCHEMA_VERSION, "request_id": request_id, "status": "error", "error": error.to_json()})
            }
        }
    }
}
