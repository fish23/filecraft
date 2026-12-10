//! AT-FC-MOD-01: lossless locations and their JSON form.

use filecraft_model::{ErrorCode, Location, RawPath, SandboxId};
use serde_json::json;

fn local(bytes: &[u8]) -> Location {
    Location::Local(RawPath::from_bytes(bytes.to_vec()))
}

#[test]
fn utf8_local_path_uses_the_readable_field() {
    let loc = local("/tmp/žluťoučký kůň/a b".as_bytes());
    assert_eq!(loc.to_json(), json!({"kind": "local", "path": "/tmp/žluťoučký kůň/a b"}));
}

#[test]
fn non_utf8_local_path_roundtrips_through_hex() {
    let raw: &[u8] = b"/tmp/\xff\xfe-name\x80";
    let loc = local(raw);
    let v = loc.to_json();
    assert_eq!(v, json!({"kind": "local", "path_bytes_hex": "2f746d702ffffe2d6e616d6580"}));
    assert_eq!(Location::from_json(&v).unwrap(), loc);
}

#[test]
fn every_byte_value_roundtrips() {
    let raw: Vec<u8> = (1u8..=255).collect();
    let loc = local(&raw);
    assert_eq!(Location::from_json(&loc.to_json()).unwrap(), loc);
}

#[test]
fn both_or_neither_path_representation_is_rejected() {
    for v in [
        json!({"kind": "local"}),
        json!({"kind": "local", "path": "/a", "path_bytes_hex": "2f61"}),
    ] {
        assert_eq!(Location::from_json(&v).unwrap_err().code, ErrorCode::InvalidParams, "{v}");
    }
}

#[test]
fn malformed_hex_and_nul_bytes_are_rejected() {
    for v in [
        json!({"kind": "local", "path_bytes_hex": "2f6"}),
        json!({"kind": "local", "path_bytes_hex": "zz"}),
        json!({"kind": "local", "path_bytes_hex": "2f00"}),
        json!({"kind": "local", "path": "/a\u{0}b"}),
        json!({"kind": "local", "path": ""}),
    ] {
        assert_eq!(Location::from_json(&v).unwrap_err().code, ErrorCode::InvalidParams, "{v}");
    }
}

#[test]
fn nested_archive_is_structural_not_a_string() {
    let outer = Location::Archive {
        container: Box::new(local(b"/data/a.zip")),
        entry: RawPath::from_bytes(b"inner.tar.gz".to_vec()),
    };
    let inner = Location::Archive {
        container: Box::new(outer.clone()),
        entry: RawPath::from_bytes(b"dir/\xffx".to_vec()),
    };
    let v = inner.to_json();
    assert_eq!(v["kind"], "archive");
    assert_eq!(v["container"]["kind"], "archive");
    assert_eq!(v["entry_bytes_hex"], "6469722fff78");
    assert_eq!(Location::from_json(&v).unwrap(), inner);
    assert_eq!(inner.archive_depth(), 2);
}

#[test]
fn archive_nesting_beyond_the_model_limit_is_rejected() {
    let mut v = json!({"kind": "local", "path": "/a.zip"});
    for _ in 0..=Location::MAX_ARCHIVE_DEPTH {
        v = json!({"kind": "archive", "container": v, "entry": "x.zip"});
    }
    assert_eq!(Location::from_json(&v).unwrap_err().code, ErrorCode::LimitExceeded);
}

#[test]
fn sandbox_location_carries_id_and_relative_path() {
    let id = SandboxId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let loc = Location::Sandbox { id, rel: RawPath::from_bytes(b"docs/a.md".to_vec()) };
    let v = loc.to_json();
    assert_eq!(v, json!({"kind": "sandbox", "id": "0123456789abcdef0123456789abcdef", "rel": "docs/a.md"}));
    assert_eq!(Location::from_json(&v).unwrap(), loc);
}

#[test]
fn sandbox_ids_are_validated() {
    for bad in ["", "xyz", "0123456789ABCDEF0123456789abcdef", "0123456789abcdef0123456789abcde"] {
        assert!(SandboxId::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn unknown_kind_is_rejected() {
    let e = Location::from_json(&json!({"kind": "ftp", "path": "/"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
}

#[test]
fn display_is_informative_only_and_lossy() {
    let loc = local(b"/tmp/\xffa");
    assert_eq!(loc.display(), "/tmp/\u{FFFD}a");
    // Two different raw paths can look alike; equality is on raw bytes.
    assert_ne!(local(b"/tmp/\xffa"), local(b"/tmp/\xfea"));
}
