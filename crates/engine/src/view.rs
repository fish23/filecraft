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
    Permissions,
}

impl SortKey {
    pub fn parse(s: &str) -> Option<SortKey> {
        match s {
            "name" => Some(SortKey::Name),
            "extension" => Some(SortKey::Extension),
            "size" => Some(SortKey::Size),
            "modified" => Some(SortKey::Modified),
            "permissions" => Some(SortKey::Permissions),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Extension => "extension",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
            SortKey::Permissions => "permissions",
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
    entries.sort_by(|a, b| compare_entries(a, b, spec));
}

/// The order of [`sort_entries`] for two entries.
pub fn compare_entries(a: &Entry, b: &Entry, spec: SortSpec) -> Ordering {
    if spec.dirs_first && is_dir(a) != is_dir(b) {
        return is_dir(b).cmp(&is_dir(a));
    }
    let by_name = natural_cmp(a.name.as_bytes(), b.name.as_bytes());
    let primary = match spec.key {
        SortKey::Name => Ordering::Equal,
        SortKey::Extension => cmp_text(extension(a.name.as_bytes()), extension(b.name.as_bytes())),
        SortKey::Size => a.size.known().cmp(&b.size.known()),
        SortKey::Modified => a.modified_ns.known().cmp(&b.modified_ns.known()),
        SortKey::Permissions => a.mode.known().map(|m| m & 0o7777).cmp(&b.mode.known().map(|m| m & 0o7777)),
    };
    let ord = primary.then(by_name);
    if spec.descending { ord.reverse() } else { ord }
}

/// What a tab's filter lets through (FC-VIEW-03): name masks (`*`, `?`, several separated by
/// `;`), extensions and a type. Masks and extensions judge files only; directories stay so the
/// panel can still be navigated, unless `kind` says otherwise.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub masks: Vec<String>,
    pub extensions: Vec<String>,
    pub kind: Option<FilterKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    File,
    Dir,
    Link,
}

impl FilterKind {
    pub fn parse(s: &str) -> Option<FilterKind> {
        match s {
            "file" => Some(FilterKind::File),
            "dir" => Some(FilterKind::Dir),
            "link" => Some(FilterKind::Link),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FilterKind::File => "file",
            FilterKind::Dir => "dir",
            FilterKind::Link => "link",
        }
    }
}

/// The longest mask text accepted.
pub const MAX_MASK: usize = 1024;

/// Case-insensitive glob: `*` any run, `?` one character.
fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t, mut star, mut mark) = (0, 0, None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

impl Filter {
    pub fn is_active(&self) -> bool {
        !self.masks.is_empty() || !self.extensions.is_empty() || self.kind.is_some()
    }

    /// Parses `a;b` into masks; `Err` names what is wrong.
    pub fn parse_masks(text: &str) -> Result<Vec<String>, String> {
        if text.len() > MAX_MASK {
            return Err(format!("a mask is at most {MAX_MASK} bytes"));
        }
        if text.contains('/') || text.contains('\0') {
            return Err("a mask is a name pattern, not a path".into());
        }
        Ok(text.split(';').map(str::trim).filter(|m| !m.is_empty()).map(|m| m.chars().flat_map(char::to_lowercase).collect()).collect())
    }

    pub fn accepts(&self, e: &Entry) -> bool {
        let dir = is_dir(e);
        match self.kind {
            Some(FilterKind::File) if e.kind != EntryKind::File => return false,
            Some(FilterKind::Dir) if !dir => return false,
            Some(FilterKind::Link) if e.kind != EntryKind::Symlink => return false,
            _ => {}
        }
        if dir {
            return true;
        }
        if !self.extensions.is_empty() {
            let ext = String::from_utf8_lossy(extension(e.name.as_bytes())).to_lowercase();
            if !self.extensions.contains(&ext) {
                return false;
            }
        }
        if !self.masks.is_empty() {
            let name: Vec<char> = e.name.display_lossy().chars().flat_map(char::to_lowercase).collect();
            if !self.masks.iter().any(|m| glob(&m.chars().collect::<Vec<_>>(), &name)) {
                return false;
            }
        }
        true
    }
}

/// One column of Custom Columns and of Full (FC-VIEW-02).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub key: &'static str,
    pub visible: bool,
    pub width: u32,
}

/// The column keys, in the default order.
pub const COLUMN_KEYS: [&str; 5] = ["name", "extension", "size", "modified", "permissions"];
/// The width limits of a column, in logical pixels.
pub const COLUMN_WIDTH: std::ops::RangeInclusive<u32> = 24..=2000;

pub fn default_columns() -> Vec<Column> {
    [300, 70, 110, 150, 100].iter().zip(COLUMN_KEYS).map(|(&width, key)| Column { key, visible: true, width }).collect()
}

pub fn filter_json(f: &Filter) -> serde_json::Value {
    serde_json::json!({"active": f.is_active(), "masks": f.masks, "extensions": f.extensions, "kind": f.kind.map(FilterKind::as_str)})
}

pub fn columns_json(columns: &[Column]) -> serde_json::Value {
    serde_json::json!({"columns": columns.iter().map(|c| serde_json::json!({"key": c.key, "visible": c.visible, "width": c.width})).collect::<Vec<_>>()})
}

/// How a tab shows its directory (FC-VIEW-01). Quick View is not one of these: it is the other
/// panel looking at this one, and belongs to the frontend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    Brief,
    #[default]
    Full,
    /// Directories from the root to the location.
    Tree,
    /// File List: one column of names.
    List,
    /// Custom Columns: the columns the tab was given.
    Custom,
    /// Pictures of the entries (drawn by a graphical frontend).
    Thumbnails,
}

impl ViewMode {
    pub const ALL: [ViewMode; 6] = [ViewMode::Full, ViewMode::Brief, ViewMode::List, ViewMode::Custom, ViewMode::Tree, ViewMode::Thumbnails];

    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::Brief => "brief",
            ViewMode::Full => "full",
            ViewMode::Tree => "tree",
            ViewMode::List => "list",
            ViewMode::Custom => "custom",
            ViewMode::Thumbnails => "thumbnails",
        }
    }

    pub fn parse(s: &str) -> Option<ViewMode> {
        ViewMode::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// Applies a `[{key, width?, visible?}]` list to `current`: the listed columns come first, in
/// that order; the rest follow hidden. The name column never hides.
pub fn arrange_columns(current: &[Column], list: &serde_json::Value) -> Result<Vec<Column>, String> {
    let list = list.as_array().ok_or("columns must be a list")?;
    let mut next: Vec<Column> = Vec::new();
    for item in list {
        let o = item.as_object().ok_or("a column is an object with a key")?;
        let key = o.get("key").and_then(serde_json::Value::as_str).ok_or("a column needs a key")?;
        let old = current.iter().find(|c| c.key == key).ok_or_else(|| format!("unknown column {key} (one of: {})", COLUMN_KEYS.join(", ")))?;
        if next.iter().any(|c| c.key == key) {
            return Err(format!("column {key} is listed twice"));
        }
        let width = match o.get("width") {
            None => old.width,
            Some(w) => w
                .as_u64()
                .and_then(|w| u32::try_from(w).ok())
                .filter(|w| COLUMN_WIDTH.contains(w))
                .ok_or_else(|| format!("width must be {}..{}", COLUMN_WIDTH.start(), COLUMN_WIDTH.end()))?,
        };
        let visible = match o.get("visible") {
            None => true,
            Some(v) => v.as_bool().ok_or("visible must be true or false")?,
        };
        if key == "name" && !visible {
            return Err("the name column cannot be hidden".into());
        }
        next.push(Column { key: old.key, visible, width });
    }
    for old in current {
        if !next.iter().any(|c| c.key == old.key) {
            next.push(Column { key: old.key, visible: old.key == "name", width: old.width });
        }
    }
    Ok(next)
}

/// Colours a rule may name besides `#rrggbb`: tokens every theme has.
pub const COLOR_NAMES: [&str; 6] = ["accent", "good", "warn", "bad", "info", "muted"];
/// The most colour rules kept.
pub const MAX_COLOR_RULES: usize = 200;

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];
const ARCHIVE_EXTENSIONS: [&str; 5] = ["zip", "tar", "gz", "tgz", "7z"];

/// The rule set offered until the user writes one.
pub fn default_color_rules() -> serde_json::Value {
    serde_json::json!([
        {"kind": "dir", "color": "accent"},
        {"kind": "link", "color": "info"},
        {"kind": "executable", "color": "good"},
        {"extensions": ARCHIVE_EXTENSIONS, "color": "warn"},
        {"extensions": IMAGE_EXTENSIONS, "color": "info"},
    ])
}

fn valid_color(c: &str) -> bool {
    COLOR_NAMES.contains(&c) || c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A colour rule: exactly one of `kind`, `extensions`, `mask`, and a `color`.
fn valid_rule(r: &serde_json::Value) -> bool {
    let Some(o) = r.as_object() else { return false };
    if o.len() != 2 || !o.get("color").and_then(serde_json::Value::as_str).is_some_and(valid_color) {
        return false;
    }
    if let Some(k) = o.get("kind") {
        matches!(k.as_str(), Some("dir" | "file" | "link" | "executable" | "writable_by_all" | "setuid" | "read_only"))
    } else if let Some(x) = o.get("extensions") {
        x.as_array().is_some_and(|a| {
            !a.is_empty() && a.len() <= 64 && a.iter().all(|e| e.as_str().is_some_and(|e| !e.is_empty() && e.len() <= 64 && !e.contains(['.', '/'])))
        })
    } else if let Some(m) = o.get("mask") {
        m.as_str().is_some_and(|m| Filter::parse_masks(m).is_ok_and(|m| !m.is_empty()))
    } else {
        false
    }
}

pub fn valid_color_rules(rules: &serde_json::Value) -> bool {
    rules.as_array().is_some_and(|a| a.len() <= MAX_COLOR_RULES && a.iter().all(valid_rule))
}

/// The colour of `e` under `rules` (first match wins): a token name or `#rrggbb`.
pub fn color_of(rules: &serde_json::Value, e: &Entry) -> Option<String> {
    let name = e.name.display_lossy().to_lowercase();
    let ext = String::from_utf8_lossy(extension(e.name.as_bytes())).to_lowercase();
    rules.as_array()?.iter().filter(|r| valid_rule(r)).find_map(|r| {
        let hit = if let Some(k) = r["kind"].as_str() {
            match k {
                "dir" => is_dir(e),
                "file" => e.kind == EntryKind::File,
                "link" => e.kind == EntryKind::Symlink,
                // By permissions: anyone may write (and it is no shared /tmp), runs as its owner
                // or group, nobody may write.
                "writable_by_all" => e.kind != EntryKind::Symlink && e.mode.known().is_some_and(|m| m & 0o1002 == 0o002),
                "setuid" => e.kind == EntryKind::File && e.mode.known().is_some_and(|m| m & 0o6000 != 0),
                "read_only" => e.kind == EntryKind::File && e.mode.known().is_some_and(|m| m & 0o222 == 0),
                _ => e.kind == EntryKind::File && e.mode.known().is_some_and(|m| m & 0o111 != 0),
            }
        } else if let Some(list) = r["extensions"].as_array() {
            !is_dir(e) && list.iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(&ext)))
        } else {
            let chars: Vec<char> = name.chars().collect();
            !is_dir(e) && Filter::parse_masks(r["mask"].as_str()?).ok()?.iter().any(|m| glob(&m.chars().collect::<Vec<_>>(), &chars))
        };
        hit.then(|| r["color"].as_str().unwrap_or_default().to_owned())
    })
}
