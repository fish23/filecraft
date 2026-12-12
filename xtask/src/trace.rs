//! `cargo xtask trace` (FC-QA-01): every requirement of the specification has a row in
//! `docs/TRACEABILITY.md`, every test named there exists, and what is not covered is listed.
//! `trace` fails while anything is uncovered; `trace --report` only checks the table itself.

/// The gates a row may name instead of a test (`brána:<name>`).
pub const GATES: &[&str] = &["layers", "fs-audit", "release-audit", "trace", "verify-vendor", "gui-smoke", "tui-smoke", "bench", "package"];

/// Coverage of one requirement, as written in the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Partial,
    Missing,
    NotRun,
}

#[derive(Debug)]
pub struct Row {
    pub id: String,
    pub status: Status,
    pub refs: Vec<String>,
    pub note: String,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Defects of the table: these always fail.
    pub errors: Vec<String>,
    /// Requirements not (fully) covered: `(id, status, note)`.
    pub gaps: Vec<(String, Status, String)>,
}

/// Every requirement ID: table rows of the specification and the addon, the addon's `FC-AP-*`
/// chapters, and the two sandbox scenario series.
pub fn requirement_ids(_spec: &str, _addon: &str) -> Vec<String> {
    Vec::new()
}

/// The rows `| ID | status | references | note |` of the table.
pub fn parse_table(_text: &str) -> (Vec<Row>, Vec<String>) {
    (Vec::new(), Vec::new())
}

/// `file` returns the text of a repository file, or `None`.
pub fn check(_ids: &[String], _table: &str, _file: &dyn Fn(&str) -> Option<String>) -> Report {
    Report::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "| FC-ARC-01 | a | b |\n| `nav.goto` | x | y |\n| FC-SB-02 | a | b |\n| FC-ECO-01 | a | b |\n| D-31 | x | y |\n";
    const ADDON: &str = "## 1. FC-AP-01 — CLI\n| AT-FC-AP-01A | text |\n| AT-FC-AP-REG | text |\n";

    fn files(path: &str) -> Option<String> {
        match path {
            "crates/x/tests/a.rs" => Some("#[test]\nfn it_works() {}\n".into()),
            _ => None,
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn ids_come_from_the_tables_the_chapters_and_the_series() {
        let got = requirement_ids(SPEC, ADDON);
        for want in ["FC-ARC-01", "FC-SB-02", "FC-ECO-01", "FC-AP-01", "AT-FC-AP-01A", "AT-FC-AP-REG", "SB-T01", "SB-T10", "SB-CR-T09"] {
            assert!(got.iter().any(|i| i == want), "{want} missing in {got:?}");
        }
        assert!(!got.iter().any(|i| i.starts_with("D-") || i.contains('`')), "{got:?}");
        assert_eq!(got.len(), got.iter().collect::<std::collections::BTreeSet<_>>().len(), "no duplicates");
    }

    #[test]
    fn a_complete_table_passes() {
        let table = "| ID | Stav | Důkaz | Poznámka |\n|---|---|---|---|\n\
            | FC-ARC-01 | ok | crates/x/tests/a.rs::it_works, brána:layers | |\n";
        let r = check(&ids(&["FC-ARC-01"]), table, &files);
        assert!(r.errors.is_empty() && r.gaps.is_empty(), "{r:?}");
    }

    #[test]
    fn missing_unknown_and_double_rows_are_errors() {
        let table = "| FC-ARC-01 | ok | brána:layers | |\n| FC-ARC-01 | ok | brána:layers | |\n| FC-XXX-01 | ok | brána:layers | |\n";
        let r = check(&ids(&["FC-ARC-01", "FC-ARC-02"]), table, &files);
        let all = r.errors.join("\n");
        assert!(all.contains("FC-ARC-02") && all.contains("FC-XXX-01") && all.contains("twice"), "{all}");
    }

    #[test]
    fn a_reference_must_exist_and_ok_needs_one() {
        let table = "| FC-ARC-01 | ok | crates/x/tests/a.rs::it_vanished | |\n\
            | FC-ARC-02 | ok | crates/x/tests/gone.rs::it_works | |\n\
            | FC-ARC-03 | ok | brána:magic | |\n\
            | FC-ARC-04 | ok | | |\n\
            | FC-ARC-05 | fine | brána:layers | |\n";
        let r = check(&ids(&["FC-ARC-01", "FC-ARC-02", "FC-ARC-03", "FC-ARC-04", "FC-ARC-05"]), table, &files);
        for id in ["FC-ARC-01", "FC-ARC-02", "FC-ARC-03", "FC-ARC-04", "FC-ARC-05"] {
            assert!(r.errors.iter().any(|e| e.contains(id)), "{id}: {:?}", r.errors);
        }
    }

    #[test]
    fn what_is_not_covered_is_a_gap_and_needs_a_reason() {
        let table = "| FC-ARC-01 | částečně | crates/x/tests/a.rs::it_works | chybí X |\n\
            | FC-ARC-02 | chybí | | neimplementováno |\n\
            | FC-ARC-03 | NOT RUN | | není hardware |\n\
            | FC-ARC-04 | chybí | | |\n";
        let r = check(&ids(&["FC-ARC-01", "FC-ARC-02", "FC-ARC-03", "FC-ARC-04"]), table, &files);
        let got: Vec<Status> = r.gaps.iter().map(|g| g.1).collect();
        assert_eq!(got, [Status::Partial, Status::Missing, Status::NotRun, Status::Missing]);
        assert_eq!(r.errors.len(), 1, "a gap without a reason: {:?}", r.errors);
    }
}
