//! `cargo xtask trace` (FC-QA-01): every requirement of the specification has a row in
//! `docs/TRACEABILITY.md`, every test named there exists, and what is not covered is listed.
//! `trace` fails while anything is uncovered; `trace --report` only checks the table itself.

/// The gates a row may name instead of a test (`brána:<name>`).
pub const GATES: &[&str] =
    &["layers", "fs-audit", "release-audit", "trace", "verify-vendor", "gui-smoke", "tui-smoke", "bench", "package", "isolated"];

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
pub fn requirement_ids(spec: &str, addon: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut add = |id: String| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    for line in spec.lines().chain(addon.lines()) {
        if let Some(cell) = line.strip_prefix("| ").and_then(|r| r.split('|').next()) {
            let cell = cell.trim();
            if (cell.starts_with("FC-") || cell.starts_with("AT-FC-")) && is_id(cell) {
                add(cell.to_owned());
            }
        }
    }
    for line in addon.lines().filter(|l| l.starts_with('#')) {
        if let Some(id) = line.split_whitespace().find(|w| w.starts_with("FC-AP-") && is_id(w)) {
            add(id.to_owned());
        }
    }
    (1..=10).for_each(|n| add(format!("SB-T{n:02}")));
    (1..=9).for_each(|n| add(format!("SB-CR-T{n:02}")));
    ids
}

fn is_id(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

/// The rows `| ID | status | references | note |` of the table.
pub fn parse_table(text: &str) -> (Vec<Row>, Vec<String>) {
    let (mut rows, mut errors) = (Vec::new(), Vec::new());
    for line in text.lines().filter(|l| l.starts_with('|')) {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        let id = cells[0];
        if !(id.starts_with("FC-") || id.starts_with("AT-") || id.starts_with("SB-")) {
            continue;
        }
        if cells.len() != 4 {
            errors.push(format!("{id}: a row has four columns"));
            continue;
        }
        let status = match cells[1] {
            "ok" => Status::Ok,
            "částečně" => Status::Partial,
            "chybí" => Status::Missing,
            "NOT RUN" => Status::NotRun,
            other => {
                errors.push(format!("{id}: unknown status {other:?}"));
                continue;
            }
        };
        let refs = cells[2].split(',').map(|r| r.trim().trim_matches('`').to_owned()).filter(|r| !r.is_empty()).collect();
        rows.push(Row { id: id.to_owned(), status, refs, note: cells[3].to_owned() });
    }
    (rows, errors)
}

/// `file` returns the text of a repository file, or `None`.
pub fn check(ids: &[String], table: &str, file: &dyn Fn(&str) -> Option<String>) -> Report {
    let (rows, errors) = parse_table(table);
    let mut report = Report { errors, gaps: Vec::new() };
    for id in ids {
        if !table.lines().any(|l| l.starts_with(&format!("| {id} |"))) {
            report.errors.push(format!("{id}: no row in the table"));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in &rows {
        let id = &row.id;
        if !ids.contains(id) {
            report.errors.push(format!("{id}: not a requirement of the specification"));
        }
        if !seen.insert(id.clone()) {
            report.errors.push(format!("{id}: listed twice"));
        }
        for r in &row.refs {
            if let Err(e) = resolve(r, file) {
                report.errors.push(format!("{id}: {e}"));
            }
        }
        match row.status {
            Status::Ok if row.refs.is_empty() => report.errors.push(format!("{id}: ok without a test or gate")),
            Status::Ok => {}
            status => {
                if row.note.is_empty() {
                    report.errors.push(format!("{id}: say why it is not covered"));
                }
                report.gaps.push((id.clone(), status, row.note.clone()));
            }
        }
    }
    report
}

/// `path::test_name`, or `brána:name`.
fn resolve(reference: &str, file: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    if let Some(gate) = reference.strip_prefix("brána:") {
        return if GATES.contains(&gate) { Ok(()) } else { Err(format!("unknown gate {gate}")) };
    }
    let Some((path, name)) = reference.split_once("::") else {
        return Err(format!("{reference}: expected path::test or brána:name"));
    };
    let text = file(path).ok_or_else(|| format!("{path}: no such file"))?;
    if text.contains(&format!("fn {name}(")) { Ok(()) } else { Err(format!("{path}: no test {name}")) }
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
