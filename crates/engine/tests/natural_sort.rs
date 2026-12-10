//! AT-FC-VIEW-03: natural sort (`file2` before `file10`), deterministic tie-break on raw bytes.

use std::cmp::Ordering;

use filecraft_engine::natural_cmp;

fn sorted(mut v: Vec<&[u8]>) -> Vec<&[u8]> {
    v.sort_by(|a, b| natural_cmp(a, b));
    v
}

#[test]
fn numbers_compare_by_value() {
    assert_eq!(sorted(vec![b"file10", b"file2", b"file1", b"file02", b"file"]), vec![&b"file"[..], b"file1", b"file2", b"file02", b"file10"]);
}

#[test]
fn case_insensitive_with_deterministic_tie_break() {
    assert_eq!(natural_cmp(b"Readme", b"readme"), Ordering::Less, "tie-break by raw bytes");
    assert_eq!(natural_cmp(b"apple", b"Banana"), Ordering::Less);
    assert_eq!(natural_cmp(b"\xc5\xbelu\xc5\xa5", b"\xc5\xbdLU\xc5\xa4"), Ordering::Greater, "Unicode case folding, then bytes");
}

#[test]
fn huge_digit_runs_do_not_overflow() {
    let a = b"x99999999999999999999999999999999999999999";
    let b = b"x100000000000000000000000000000000000000000";
    assert_eq!(natural_cmp(a, b), Ordering::Less);
}

#[test]
fn invalid_utf8_is_ordered_and_total() {
    let mut v: Vec<&[u8]> = vec![b"\xff", b"a", b"\xfe1", b"\xfe10", b"\xfe2"];
    v.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(v, vec![&b"a"[..], b"\xfe1", b"\xfe2", b"\xfe10", b"\xff"]);
    for x in &v {
        assert_eq!(natural_cmp(x, x), Ordering::Equal);
    }
}
