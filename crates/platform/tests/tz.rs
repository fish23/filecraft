//! Local time (FC.04 rest): TZif and POSIX `TZ` rules without a time-zone crate. Panel dates
//! and the trash `DeletionDate` (XDG Trash spec: local time) use it.

#![cfg(unix)]

use std::ffi::OsStr;
use std::path::Path;

use filecraft_platform::{TimeZone, civil, zone_from};
use filecraft_testkit::TempDir;

/// Seconds since the epoch of a UTC civil time (counted day by day, independent of `civil`).
fn utc(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mut days: i64 = (1970..y).map(|yy| if leap(yy) { 366 } else { 365 }).sum();
    let month_days = [31, if leap(y) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    days += month_days[..(mo as usize - 1)].iter().sum::<i64>() + i64::from(d) - 1;
    days * 86_400 + i64::from(h) * 3600 + i64::from(mi) * 60 + i64::from(s)
}

#[test]
fn civil_dates() {
    assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
    assert_eq!(civil(1_765_324_800), (2025, 12, 10, 0, 0, 0));
    assert_eq!(civil(-1), (1969, 12, 31, 23, 59, 59));
    assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0), "leap day of a 400-year leap year");
    assert_eq!(utc(2026, 3, 29, 1, 0, 0), 1_774_746_000);
}

#[test]
fn central_european_rule_switches_on_the_last_sundays_at_utc_one() {
    let z = TimeZone::from_posix("CET-1CEST,M3.5.0,M10.5.0/3").expect("valid rule");
    assert_eq!(z.offset_at(utc(2026, 1, 15, 12, 0, 0)), 3600);
    assert_eq!(z.offset_at(utc(2026, 3, 29, 0, 59, 59)), 3600);
    assert_eq!(z.offset_at(utc(2026, 3, 29, 1, 0, 0)), 7200);
    assert_eq!(z.offset_at(utc(2026, 7, 1, 12, 0, 0)), 7200);
    assert_eq!(z.offset_at(utc(2026, 10, 25, 0, 59, 59)), 7200);
    assert_eq!(z.offset_at(utc(2026, 10, 25, 1, 0, 0)), 3600);
    assert_eq!(z.local(utc(2026, 12, 10, 14, 7, 0)), (2026, 12, 10, 15, 7, 0));
}

#[test]
fn southern_and_us_rules_and_quoted_names() {
    let syd = TimeZone::from_posix("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
    assert_eq!(syd.offset_at(utc(2026, 1, 15, 0, 0, 0)), 11 * 3600, "summer spans the new year");
    assert_eq!(syd.offset_at(utc(2026, 7, 15, 0, 0, 0)), 10 * 3600);
    let ny = TimeZone::from_posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
    assert_eq!(ny.offset_at(utc(2026, 3, 8, 6, 59, 59)), -5 * 3600);
    assert_eq!(ny.offset_at(utc(2026, 3, 8, 7, 0, 0)), -4 * 3600);
    assert_eq!(TimeZone::from_posix("<+03>-3").unwrap().offset_at(0), 3 * 3600);
    assert_eq!(TimeZone::from_posix("<-0330>3:30").unwrap().offset_at(0), -(3 * 3600 + 1800));
    assert_eq!(TimeZone::from_posix("UTC0").unwrap().offset_at(0), 0);
    let julian = TimeZone::from_posix("XXX0YYY,J60/0,J300/0").unwrap();
    assert_eq!(julian.offset_at(utc(2024, 2, 29, 12, 0, 0)), 0, "J60 is March 1 even in leap years");
    assert_eq!(julian.offset_at(utc(2024, 3, 1, 0, 0, 0)), 3600);
}

#[test]
fn bad_posix_rules_are_refused() {
    for bad in [
        "",
        "CET",
        "C-1",
        "CET-1CEST",
        "CET-1CEST,M13.1.0,M1.1.0",
        "CET-1CEST,M3.0.0,M10.5.0",
        "CET-25",
        "CET-1 junk",
        "<+0>-1",
        "CET-1CEST,M3.5.7,M10.5.0",
    ] {
        assert!(TimeZone::from_posix(bad).is_none(), "{bad:?} must be refused");
    }
}

/// A TZif v2 file: an empty v1 block, then 64-bit transitions, types and a footer.
fn tzif(transitions: &[(i64, u8)], types: &[i32], footer: &str) -> Vec<u8> {
    let header = |timecnt: u32, typecnt: u32, charcnt: u32| {
        let mut h = b"TZif2".to_vec();
        h.extend_from_slice(&[0; 15]);
        for n in [0, 0, 0, timecnt, typecnt, charcnt] {
            h.extend_from_slice(&u32::to_be_bytes(n));
        }
        h
    };
    let mut b = header(0, 1, 4);
    b.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    b.extend_from_slice(b"UTC\0");
    b.extend(header(u32::try_from(transitions.len()).unwrap(), u32::try_from(types.len()).unwrap(), 4));
    for (t, _) in transitions {
        b.extend_from_slice(&t.to_be_bytes());
    }
    b.extend(transitions.iter().map(|(_, i)| *i));
    for off in types {
        b.extend_from_slice(&off.to_be_bytes());
        b.extend_from_slice(&[0, 0]);
    }
    b.extend_from_slice(b"UTC\0");
    b.push(b'\n');
    b.extend_from_slice(footer.as_bytes());
    b.push(b'\n');
    b
}

#[test]
fn tzif_transitions_then_the_footer_rule() {
    let b = tzif(&[(0, 1), (1000, 2)], &[1800, 3600, 7200], "CET-1CEST,M3.5.0,M10.5.0/3");
    let z = TimeZone::from_tzif(&b).expect("valid file");
    assert_eq!(z.offset_at(-5), 1800, "before the first transition: type 0");
    assert_eq!(z.offset_at(0), 3600);
    assert_eq!(z.offset_at(999), 3600);
    assert_eq!(z.offset_at(1000), 7200, "last transition still applies until the rule takes over");
    assert_eq!(z.offset_at(utc(2026, 1, 1, 0, 0, 0)), 3600, "after the last transition the footer rule decides");
    assert_eq!(z.offset_at(utc(2026, 7, 1, 0, 0, 0)), 7200);
    let no_footer = TimeZone::from_tzif(&tzif(&[(0, 1)], &[0, 3600], "")).unwrap();
    assert_eq!(no_footer.offset_at(utc(2026, 7, 1, 0, 0, 0)), 3600, "no rule: the last type stays");
}

#[test]
fn hostile_tzif_is_refused_without_panicking() {
    let good = tzif(&[(0, 1), (1000, 2)], &[1800, 3600, 7200], "CET-1CEST,M3.5.0,M10.5.0/3");
    for len in 0..good.len() - 1 {
        // Every truncation either fails or (at the footer) is refused; nothing panics.
        assert!(TimeZone::from_tzif(&good[..len]).is_none(), "truncated at {len} accepted");
    }
    let mut magic = good.clone();
    magic[0] = b'X';
    assert!(TimeZone::from_tzif(&magic).is_none());
    assert!(TimeZone::from_tzif(&tzif(&[(0, 5)], &[0, 3600], "")).is_none(), "type index out of range");
    assert!(TimeZone::from_tzif(&tzif(&[(10, 0), (10, 1)], &[0, 3600], "")).is_none(), "transitions must ascend");
    assert!(TimeZone::from_tzif(&tzif(&[(0, 0)], &[0], "NOT A RULE")).is_none(), "bad footer");
    let mut huge = good.clone();
    huge[44 + 32..44 + 36].copy_from_slice(&u32::MAX.to_be_bytes()); // v2 timecnt
    assert!(TimeZone::from_tzif(&huge).is_none(), "absurd counts");
    assert!(TimeZone::from_tzif(&vec![0u8; 400 << 10]).is_none(), "oversized input");
}

#[test]
fn system_zoneinfo_prague_when_installed() {
    let Ok(b) = std::fs::read("/usr/share/zoneinfo/Europe/Prague") else {
        eprintln!("NOT RUN: /usr/share/zoneinfo/Europe/Prague missing");
        return;
    };
    let z = TimeZone::from_tzif(&b).expect("system file parses");
    assert_eq!(z.offset_at(utc(2026, 7, 1, 12, 0, 0)), 7200);
    assert_eq!(z.offset_at(utc(2026, 12, 10, 12, 0, 0)), 3600);
    assert_eq!(z.offset_at(utc(1975, 7, 1, 12, 0, 0)), 3600, "no summer time in Czechoslovakia 1950-1978");
    assert_eq!(z.offset_at(utc(1980, 7, 1, 12, 0, 0)), 7200);
}

#[test]
fn where_the_zone_comes_from() {
    let t = TempDir::new("tz");
    let cet = tzif(&[(0, 0)], &[3600], "CET-1CEST,M3.5.0,M10.5.0/3");
    t.file("zoneinfo/Europe/Test", &cet);
    t.file("localtime", &tzif(&[(0, 0)], &[-3600], "<-01>1"));
    let zi = t.path().join("zoneinfo");
    let lt = t.path().join("localtime");
    let july = utc(2026, 7, 1, 0, 0, 0);
    assert_eq!(zone_from(None, &lt, &zi).offset_at(july), -3600, "TZ unset: /etc/localtime");
    assert_eq!(zone_from(None, Path::new("/nonexistent"), &zi).offset_at(july), 0, "nothing: UTC");
    assert_eq!(zone_from(Some(OsStr::new("Europe/Test")), &lt, &zi).offset_at(july), 7200);
    assert_eq!(zone_from(Some(OsStr::new(":Europe/Test")), &lt, &zi).offset_at(july), 7200);
    let abs = zi.join("Europe/Test");
    assert_eq!(zone_from(Some(abs.as_os_str()), &lt, &zi).offset_at(july), 7200, "absolute TZif path");
    assert_eq!(zone_from(Some(OsStr::new("EST5EDT,M3.2.0,M11.1.0")), &lt, &zi).offset_at(july), -4 * 3600, "POSIX rule");
    assert_eq!(zone_from(Some(OsStr::new("")), &lt, &zi).offset_at(july), 0, "empty TZ is UTC");
    t.file("secret", &cet);
    assert_eq!(zone_from(Some(OsStr::new("../secret")), &lt, &zi).offset_at(july), 0, "no `..` out of the zoneinfo directory");
    assert_eq!(zone_from(Some(OsStr::new("Nowhere/Zone")), &lt, &zi).offset_at(july), 0, "unknown name: UTC");
}
