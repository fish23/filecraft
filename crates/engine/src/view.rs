//! Panel view logic (FC-VIEW-03): natural sort, sort keys, hidden filter. Presentation-neutral.

use std::cmp::Ordering;

use filecraft_model::{Entry, EntryKind};

/// Splits into runs of ASCII digits and runs of everything else.
fn tokens(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut i = 0;
    std::iter::from_fn(move || {
        if i >= s.len() {
            return None;
        }
        let digit = s[i].is_ascii_digit();
        let start = i;
        while i < s.len() && s[i].is_ascii_digit() == digit {
            i += 1;
        }
        Some(&s[start..i])
    })
}

fn cmp_number(a: &[u8], b: &[u8]) -> Ordering {
    let ta = a.iter().position(|&c| c != b'0').map_or(&a[a.len()..], |p| &a[p..]);
    let tb = b.iter().position(|&c| c != b'0').map_or(&b[b.len()..], |p| &b[p..]);
    // Value first (length of the significant digits, then digits), then fewer leading zeros.
    ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| a.len().cmp(&b.len()))
}

fn cmp_text(a: &[u8], b: &[u8]) -> Ordering {
    match (std::str::from_utf8(a), std::str::from_utf8(b)) {
        (Ok(x), Ok(y)) => x.chars().flat_map(char::to_lowercase).cmp(y.chars().flat_map(char::to_lowercase)),
        _ => a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase)),
    }
}

/// Natural, case-insensitive order (`file2` < `file10`), total and deterministic: equal-looking
/// names are ordered by their raw bytes.
pub fn natural_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let mut ta = tokens(a);
    let mut tb = tokens(b);
    loop {
        match (ta.next(), tb.next()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x[0].is_ascii_digit(), y[0].is_ascii_digit()) {
                    (true, true) => cmp_number(x, y),
                    (false, false) => cmp_text(x, y),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Extension,
    Size,
    Modified,
}

impl SortKey {
    pub fn parse(s: &str) -> Option<SortKey> {
        match s {
            "name" => Some(SortKey::Name),
            "extension" => Some(SortKey::Extension),
            "size" => Some(SortKey::Size),
            "modified" => Some(SortKey::Modified),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Extension => "extension",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SortSpec {
    pub key: SortKey,
    pub descending: bool,
    pub dirs_first: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        SortSpec { key: SortKey::Name, descending: false, dirs_first: true }
    }
}

fn extension(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b'.') {
        Some(0) | None => b"",
        Some(p) => &name[p + 1..],
    }
}

fn is_dir(e: &Entry) -> bool {
    e.kind == EntryKind::Dir
}

/// Sorts entries in place. Directories stay first regardless of direction; ties fall back to
/// the natural name order, so the result is deterministic.
pub fn sort_entries(entries: &mut [Entry], spec: SortSpec) {
    entries.sort_by(|a, b| {
        if spec.dirs_first && is_dir(a) != is_dir(b) {
            return is_dir(b).cmp(&is_dir(a));
        }
        let by_name = natural_cmp(a.name.as_bytes(), b.name.as_bytes());
        let primary = match spec.key {
            SortKey::Name => Ordering::Equal,
            SortKey::Extension => cmp_text(extension(a.name.as_bytes()), extension(b.name.as_bytes())),
            SortKey::Size => a.size.known().cmp(&b.size.known()),
            SortKey::Modified => a.modified_ns.known().cmp(&b.modified_ns.known()),
        };
        let ord = primary.then(by_name);
        if spec.descending { ord.reverse() } else { ord }
    });
}
