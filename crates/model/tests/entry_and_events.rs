//! AT-FC-MOD-02, AT-FC-ARC-10: entries with unknown/error metadata; frontend-neutral decisions,
//! progress and notices.

use filecraft_model::{
    DecisionOption, DecisionRequest, DecisionResponse, Entry, EntryKind, ErrorCode, Field, Location, Notice, NoticeLevel,
    ProgressEvent, RawPath,
};
use serde_json::json;

#[test]
fn entry_json_keeps_raw_name_and_marks_unknown_fields() {
    let e = Entry {
        name: RawPath::from_bytes(b"\xffdata.bin".to_vec()),
        kind: EntryKind::File,
        size: Field::Known(42),
        modified_ns: Field::Unknown,
        mode: Field::Error(ErrorCode::PermissionDenied),
        identity: None,
    };
    let v = e.to_json();
    assert_eq!(v["name_bytes_hex"], "ff646174612e62696e");
    assert!(v.get("name").is_none());
    assert_eq!(v["kind"], "file");
    assert_eq!(v["size"], json!({"known": 42}));
    assert_eq!(v["modified_ns"], json!("unknown"));
    assert_eq!(v["mode"], json!({"error": "permission_denied"}));
}

#[test]
fn entry_kinds_have_stable_names() {
    let names: Vec<_> = [EntryKind::File, EntryKind::Dir, EntryKind::Symlink, EntryKind::Other].iter().map(|k| k.as_str()).collect();
    assert_eq!(names, ["file", "dir", "symlink", "other"]);
}

#[test]
fn collision_decision_roundtrips_and_validates_the_answer() {
    let req = DecisionRequest {
        id: 7,
        operation_id: Some(3),
        kind: "collision".into(),
        message: "Target exists".into(),
        subject: Some(Location::Local(RawPath::from_bytes(b"/t/a".to_vec()))),
        options: vec![
            DecisionOption::new("overwrite", "Overwrite"),
            DecisionOption::new("skip", "Skip"),
            DecisionOption::new("rename", "Rename"),
        ],
        apply_to_rest: true,
    };
    let v = req.to_json();
    assert_eq!(v["options"][1]["id"], "skip");
    assert_eq!(v["apply_to_rest"], true);
    assert!(req.accepts(&DecisionResponse { request_id: 7, option: "skip".into(), apply_to_rest: true }));
    assert!(!req.accepts(&DecisionResponse { request_id: 7, option: "delete".into(), apply_to_rest: false }));
    assert!(!req.accepts(&DecisionResponse { request_id: 8, option: "skip".into(), apply_to_rest: false }));
}

#[test]
fn apply_to_rest_is_refused_when_the_request_does_not_offer_it() {
    let req = DecisionRequest {
        id: 1,
        operation_id: None,
        kind: "confirm_delete".into(),
        message: "Delete 3 items permanently?".into(),
        subject: None,
        options: vec![DecisionOption::new("confirm", "Delete"), DecisionOption::new("cancel", "Cancel")],
        apply_to_rest: false,
    };
    assert!(!req.accepts(&DecisionResponse { request_id: 1, option: "confirm".into(), apply_to_rest: true }));
}

#[test]
fn progress_and_notice_json() {
    let p = ProgressEvent { operation_id: 3, done_bytes: 10, total_bytes: Some(100), done_items: 1, total_items: None };
    assert_eq!(
        p.to_json(),
        json!({"operation_id": 3, "done_bytes": 10, "total_bytes": 100, "done_items": 1, "total_items": null})
    );
    let n = Notice { level: NoticeLevel::Warning, code: Some(ErrorCode::NotFound), message: "gone".into() };
    assert_eq!(n.to_json(), json!({"level": "warning", "code": "not_found", "message": "gone"}));
}
