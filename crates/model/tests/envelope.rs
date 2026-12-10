//! AT-FC-MOD-04, AT-FC-MOD-05, AT-FC-SEC-05: command envelope, structured errors, input limits.

use filecraft_model::{CommandEnvelope, ErrorCode, FcError, Limits, ResponseEnvelope};
use serde_json::json;

#[test]
fn valid_envelope_parses() {
    let env = CommandEnvelope::parse(
        r#"{"schema":1,"request_id":"r1","command":"nav.goto","params":{"target":"left"}}"#,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(env.request_id, "r1");
    assert_eq!(env.command, "nav.goto");
    assert_eq!(env.params, json!({"target": "left"}));
}

#[test]
fn params_default_to_an_empty_object() {
    let env = CommandEnvelope::parse(r#"{"schema":1,"request_id":"r","command":"list_commands"}"#, &Limits::default()).unwrap();
    assert_eq!(env.params, json!({}));
}

#[test]
fn malformed_envelopes_are_invalid_requests() {
    for s in [
        "",
        "not json",
        "[]",
        r#"{"schema":2,"request_id":"r","command":"x"}"#,
        r#"{"schema":1,"command":"x"}"#,
        r#"{"schema":1,"request_id":"r"}"#,
        r#"{"schema":1,"request_id":"r","command":"x","params":[]}"#,
        r#"{"schema":1,"request_id":"r","command":"x","extra":true}"#,
        r#"{"schema":1,"request_id":"","command":"x"}"#,
    ] {
        let e = CommandEnvelope::parse(s, &Limits::default()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidRequest, "{s}");
    }
}

#[test]
fn oversized_input_is_rejected_before_parsing() {
    let limits = Limits { max_request_bytes: 64, ..Limits::default() };
    let s = format!(r#"{{"schema":1,"request_id":"r","command":"x","params":{{"p":"{}"}}}}"#, "a".repeat(100));
    assert_eq!(CommandEnvelope::parse(&s, &limits).unwrap_err().code, ErrorCode::LimitExceeded);
}

#[test]
fn deep_nesting_is_rejected_without_recursion() {
    let depth = 100_000;
    let s = format!(r#"{{"schema":1,"request_id":"r","command":"x","params":{{"a":{}{}}}}}"#, "[".repeat(depth), "]".repeat(depth));
    let limits = Limits { max_request_bytes: 1 << 20, ..Limits::default() };
    assert_eq!(CommandEnvelope::parse(&s, &limits).unwrap_err().code, ErrorCode::LimitExceeded);
}

#[test]
fn brackets_inside_strings_do_not_count_as_depth() {
    let s = format!(r#"{{"schema":1,"request_id":"r","command":"x","params":{{"a":"{}"}}}}"#, "[[[[\\\"[[".repeat(50));
    assert!(CommandEnvelope::parse(&s, &Limits::default()).is_ok());
}

#[test]
fn ok_and_error_responses_are_mutually_exclusive() {
    let ok = ResponseEnvelope::ok("r1", json!({"n": 1})).to_json();
    assert_eq!(ok, json!({"schema": 1, "request_id": "r1", "status": "ok", "data": {"n": 1}}));
    let err = ResponseEnvelope::error("r2", FcError::new(ErrorCode::PolicyDenied, "no")).to_json();
    assert_eq!(err["status"], "error");
    assert!(err.get("data").is_none());
    assert_eq!(err["error"]["code"], "policy_denied");
    assert_eq!(err["error"]["retryable"], false);
}

#[test]
fn error_codes_have_stable_names_and_retryability() {
    assert_eq!(ErrorCode::Io.as_str(), "io");
    assert!(FcError::new(ErrorCode::Busy, "x").retryable);
    assert!(!FcError::new(ErrorCode::InvalidParams, "x").retryable);
    assert_eq!(ErrorCode::from_name("outside_root"), Some(ErrorCode::OutsideRoot));
    assert_eq!(ErrorCode::from_name("nope"), None);
}
