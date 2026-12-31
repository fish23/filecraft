//! Multi-Rename (FC-REN-01/02, D-30): Total Commander masks, live preview without any I/O, and
//! a safe two-phase apply.
//!
//! Masks: name `[N]` (name without the last extension), `[N2-5]` (characters 2 to 5, 1-based,
//! inclusive), `[N3]`, `[N2-]`; extension `[E]`, `[E1-2]`…; `[C]` counter; `[YMD]`, `[hms]`
//! and the single fields `[Y]`, `[M]`, `[D]`, `[h]`, `[m]`, `[s]` from the modification time
//! (local time); `[[` and `]]` are literal brackets. Then search/replace (plain by default,
//! regular expressions only when asked, D-30) on the whole new name, then upper/lower case.
//!
//! Apply: every changed name is first moved to a unique temporary name, then to its final name,
//! both with `renameat2(RENAME_NOREPLACE)`, so swaps (a↔b) and cycles work and nothing is ever
//! overwritten. The journal records each step; a failure rolls the batch back.

use std::path::{Path, PathBuf};

use filecraft_model::{ErrorCode, FcError, RawPath};
use filecraft_platform::{EntryNeed, HostScope, Need, Scope, TimeZone, path_to_raw, raw_to_path};

use crate::journal::Journal;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Case {
    #[default]
    Unchanged,
    Lower,
    Upper,
    /// First letter upper, the rest lower.
    FirstUpper,
    /// Each word's first letter upper.
    WordsUpper,
}

impl Case {
    pub fn parse(s: &str) -> Option<Case> {
        Some(match s {
            "unchanged" => Case::Unchanged,
            "lower" => Case::Lower,
            "upper" => Case::Upper,
            "first_upper" => Case::FirstUpper,
            "words_upper" => Case::WordsUpper,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenameSpec {
    pub name_mask: String,
    pub ext_mask: String,
    pub search: String,
    pub replace: String,
    /// Regular expressions instead of plain text (off by default, D-30).
    pub regex: bool,
    pub case_sensitive: bool,
    pub case: Case,
    pub counter_start: i64,
    pub counter_step: i64,
    pub counter_digits: usize,
}

impl Default for RenameSpec {
    fn default() -> Self {
        RenameSpec {
            name_mask: "[N]".into(),
            ext_mask: "[E]".into(),
            search: String::new(),
            replace: String::new(),
            regex: false,
            case_sensitive: false,
            case: Case::Unchanged,
            counter_start: 1,
            counter_step: 1,
            counter_digits: 1,
        }
    }
}

/// One entry to rename.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: RawPath,
    pub is_dir: bool,
    pub mtime_ns: Option<i128>,
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

/// Largest pattern and result the masks accept (bounded work, FC-REN-01).
const MAX_PATTERN: usize = 1024;
const MAX_NAME: usize = 255;

/// Name and extension of a file name (directories have no extension; a leading dot is part of
/// the name: `.bashrc` has none).
fn split(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

/// Characters `from..=to` (1-based; `to` = None: to the end) of `s`.
fn range(s: &str, from: usize, to: Option<usize>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let start = from.saturating_sub(1).min(chars.len());
    let end = to.unwrap_or(chars.len()).min(chars.len());
    if start >= end { String::new() } else { chars[start..end].iter().collect() }
}

/// `[N…]`/`[E…]` arguments: ``, `3`, `2-5`, `2-`.
fn parse_range(arg: &str) -> Option<(usize, Option<usize>)> {
    if arg.is_empty() {
        return Some((1, None));
    }
    match arg.split_once('-') {
        None => {
            let n: usize = arg.parse().ok()?;
            (n > 0).then_some((n, Some(n)))
        }
        Some((a, b)) => {
            let a: usize = a.parse().ok()?;
            let b: Option<usize> = if b.is_empty() { None } else { Some(b.parse().ok()?) };
            (a > 0 && b.is_none_or(|b| b >= a)).then_some((a, b))
        }
    }
}

struct Ctx<'a> {
    name: &'a str,
    ext: &'a str,
    counter: String,
    time: Option<(i64, u32, u32, u32, u32, u32)>,
}

fn expand(mask: &str, c: &Ctx<'_>) -> Result<String, FcError> {
    if mask.len() > MAX_PATTERN {
        return Err(invalid("mask too long"));
    }
    let mut out = String::new();
    let mut rest = mask;
    while let Some(i) = rest.find(['[', ']']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(r) = tail.strip_prefix("[[") {
            out.push('[');
            rest = r;
            continue;
        }
        if let Some(r) = tail.strip_prefix("]]") {
            out.push(']');
            rest = r;
            continue;
        }
        if tail.starts_with(']') {
            return Err(invalid("unmatched ] in the mask (write ]] for a bracket)"));
        }
        let close = tail.find(']').ok_or_else(|| invalid("unclosed [ in the mask (write [[ for a bracket)"))?;
        let token = &tail[1..close];
        let t = c.time;
        let two = |v: u32| format!("{v:02}");
        let field = |f: &dyn Fn((i64, u32, u32, u32, u32, u32)) -> String| t.map(f).ok_or_else(|| invalid("no modification time for a date mask"));
        let piece = match token {
            "C" => c.counter.clone(),
            "YMD" => field(&|t| format!("{:04}{}{}", t.0, two(t.1), two(t.2)))?,
            "hms" => field(&|t| format!("{}{}{}", two(t.3), two(t.4), two(t.5)))?,
            "Y" => field(&|t| format!("{:04}", t.0))?,
            "M" => field(&|t| two(t.1))?,
            "D" => field(&|t| two(t.2))?,
            "h" => field(&|t| two(t.3))?,
            "m" => field(&|t| two(t.4))?,
            "s" => field(&|t| two(t.5))?,
            _ if token.starts_with('N') => {
                let (a, b) = parse_range(&token[1..]).ok_or_else(|| invalid(format!("bad mask [{token}]")))?;
                range(c.name, a, b)
            }
            _ if token.starts_with('E') => {
                let (a, b) = parse_range(&token[1..]).ok_or_else(|| invalid(format!("bad mask [{token}]")))?;
                range(c.ext, a, b)
            }
            _ => return Err(invalid(format!("unknown mask [{token}]"))),
        };
        out.push_str(&piece);
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn apply_case(s: &str, case: Case) -> String {
    match case {
        Case::Unchanged => s.to_owned(),
        Case::Lower => s.to_lowercase(),
        Case::Upper => s.to_uppercase(),
        Case::FirstUpper => {
            let lower = s.to_lowercase();
            let mut c = lower.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
        Case::WordsUpper => {
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for ch in s.chars() {
                if start {
                    out.extend(ch.to_uppercase());
                } else {
                    out.extend(ch.to_lowercase());
                }
                start = !ch.is_alphanumeric();
            }
            out
        }
    }
}

/// A compiled spec: masks are checked once, the search pattern built once.
pub struct Renamer {
    spec: RenameSpec,
    pattern: Option<regex::Regex>,
    zone: TimeZone,
}

impl Renamer {
    pub fn new(spec: RenameSpec, zone: TimeZone) -> Result<Renamer, FcError> {
        let pattern = if spec.search.is_empty() {
            None
        } else {
            if spec.search.len() > MAX_PATTERN || spec.replace.len() > MAX_PATTERN {
                return Err(invalid("search or replace text too long"));
            }
            let source = if spec.regex { spec.search.clone() } else { regex::escape(&spec.search) };
            let re = regex::RegexBuilder::new(&source)
                .case_insensitive(!spec.case_sensitive)
                .size_limit(1 << 20)
                .dfa_size_limit(1 << 20)
                .build()
                .map_err(|e| invalid(format!("search pattern: {e}")))?;
            Some(re)
        };
        Ok(Renamer { spec, pattern, zone })
    }

    /// The new name of the `index`-th item (index drives the counter). Never touches the disk.
    pub fn new_name(&self, item: &Item, index: usize) -> Result<RawPath, FcError> {
        let Some(name) = item.name.to_str() else {
            // Bytes that are not UTF-8 are never transformed lossily: only "keep as is" passes.
            let identity = self.spec.name_mask == "[N]" && self.spec.ext_mask == "[E]" && self.pattern.is_none() && self.spec.case == Case::Unchanged;
            return if identity { Ok(item.name.clone()) } else { Err(invalid("the name is not valid UTF-8; it is left as it is")) };
        };
        let (n, e) = split(name, item.is_dir);
        let idx = i64::try_from(index).unwrap_or(i64::MAX);
        let value = self.spec.counter_start.saturating_add(self.spec.counter_step.saturating_mul(idx));
        let counter = if value < 0 {
            format!("-{:0w$}", value.unsigned_abs(), w = self.spec.counter_digits)
        } else {
            format!("{value:0w$}", w = self.spec.counter_digits)
        };
        let time = item.mtime_ns.map(|ns| self.zone.local(i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or(0)));
        let c = Ctx { name: n, ext: e, counter, time };
        let base = expand(&self.spec.name_mask, &c)?;
        let ext = expand(&self.spec.ext_mask, &c)?;
        let mut out = if ext.is_empty() { base } else { format!("{base}.{ext}") };
        if let Some(re) = &self.pattern {
            let rep = if self.spec.regex { self.spec.replace.clone() } else { self.spec.replace.replace('$', "$$") };
            out = re.replace_all(&out, rep.as_str()).into_owned();
        }
        out = apply_case(&out, self.spec.case);
        if out.is_empty() || out == "." || out == ".." || out.contains('/') || out.contains('\0') {
            return Err(invalid(format!("\"{out}\" is not a valid name")));
        }
        if out.len() > MAX_NAME {
            return Err(invalid("the new name is longer than 255 bytes"));
        }
        Ok(RawPath::from_bytes(out.into_bytes()))
    }
}

/// One row of a plan: `new` is `Err` when this item cannot be renamed.
#[derive(Clone, Debug)]
pub struct Row {
    pub old: RawPath,
    pub new: Result<RawPath, FcError>,
}

/// Previews a batch in `dir`: per item the new name or why not, plus collisions with each other
/// and with entries `others` (names in the directory that are not being renamed).
pub fn preview(renamer: &Renamer, items: &[Item], others: &[RawPath]) -> Vec<Row> {
    let mut rows: Vec<Row> = items.iter().enumerate().map(|(i, it)| Row { old: it.name.clone(), new: renamer.new_name(it, i) }).collect();
    // Decide on the names as computed, before any row is turned into an error.
    let names: Vec<Option<Vec<u8>>> = rows.iter().map(|r| r.new.as_ref().ok().map(|n| n.as_bytes().to_vec())).collect();
    for (i, row) in rows.iter_mut().enumerate() {
        let Some(new) = &names[i] else { continue };
        let twin = names.iter().enumerate().any(|(j, n)| j != i && n.as_ref() == Some(new));
        let taken = others.iter().any(|o| o.as_bytes() == new.as_slice());
        let shown = String::from_utf8_lossy(new).into_owned();
        if twin {
            row.new = Err(FcError::new(ErrorCode::AlreadyExists, format!("two entries would be named \"{shown}\"")));
        } else if taken {
            row.new = Err(FcError::new(ErrorCode::AlreadyExists, format!("\"{shown}\" exists and is not being renamed")));
        }
    }
    rows
}

/// What was renamed (old → new), for the result list and Undo.
#[derive(Clone, Debug, Default)]
pub struct Applied {
    pub done: Vec<(RawPath, RawPath)>,
    pub failed: Vec<(RawPath, FcError)>,
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn temp_name() -> RawPath {
    RawPath::from_bytes(format!(".filecraft-ren-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).into_bytes())
}

/// Renames `pairs` (old → new) inside `dir` in two phases (unrestricted session).
pub fn apply(dir: &Path, pairs: &[(RawPath, RawPath)], journal_dir: Option<&Path>) -> Result<Applied, FcError> {
    apply_in(&HostScope, dir, pairs, journal_dir)
}

/// Where the file system does not tell `A` from `a`: whether both name the same entry. (The same
/// file under two names that differ otherwise is a hard link, two entries.)
pub(crate) fn one_entry(dir: &filecraft_platform::DirHandle, a: &RawPath, b: &RawPath) -> bool {
    if filecraft_platform::capabilities().case_sensitive || a.display_lossy().to_lowercase() != b.display_lossy().to_lowercase() {
        return false;
    }
    let id = |n: &RawPath| dir.stamp(n).ok().flatten().map(|s| (s.dev, s.ino));
    id(a).is_some_and(|x| id(b) == Some(x))
}

/// Renames `pairs` (old → new) inside `dir` in two phases. Rows equal to their old name are
/// skipped. Every name is checked through `scope` when the batch runs, and every rename goes
/// through the one directory handle opened then (review P1). Any failure rolls the whole batch
/// back; the error says what happened.
pub fn apply_in(scope: &dyn Scope, dir: &Path, pairs: &[(RawPath, RawPath)], journal_dir: Option<&Path>) -> Result<Applied, FcError> {
    let pairs: Vec<&(RawPath, RawPath)> = pairs.iter().filter(|(o, n)| o != n).collect();
    let d = scope.dir(&path_to_raw(dir), Need::Write)?;
    for (old, new) in &pairs {
        scope.entry(&path_to_raw(&dir.join(raw_to_path(old))), EntryNeed::Change)?;
        scope.entry(&path_to_raw(&dir.join(raw_to_path(new))), EntryNeed::New)?;
    }
    let mut journal = journal_dir.map(|j| Journal::begin(j, "rename")).transpose().map_err(|e| {
        // Unlike a copy, a crash here would leave files under temporary names: no record, no step.
        if crate::journal::disk_full(&e) {
            FcError::new(e.code, "the disk is full: Multi-Rename needs a little space for its safety record")
        } else {
            e
        }
    })?;
    // Stale check: every source still there, every target free unless it is itself a source.
    for (old, new) in &pairs {
        if !d.exists(old) {
            return Err(FcError::new(ErrorCode::StaleGeneration, format!("{} is gone; preview again", old.display_lossy())));
        }
        let is_source = pairs.iter().any(|(o, _)| o == new);
        if !is_source && d.exists(new) && !pairs.iter().any(|(o, _)| one_entry(&d, o, new)) {
            return Err(FcError::new(ErrorCode::StaleGeneration, format!("{} appeared meanwhile; preview again", new.display_lossy())));
        }
    }
    let host = |n: &RawPath| -> PathBuf { dir.join(raw_to_path(n)) };
    let mut temps: Vec<(RawPath, RawPath)> = Vec::new(); // (original, temp)
    let rollback = |temps: &[(RawPath, RawPath)], finals: &[(RawPath, RawPath)]| {
        for (orig, fin) in finals.iter().rev() {
            let _ = d.rename(fin, &d, orig, false);
        }
        for (orig, tmp) in temps.iter().rev() {
            let _ = d.rename(tmp, &d, orig, false);
        }
    };
    for (old, _) in &pairs {
        let tmp = temp_name();
        if let Some(j) = journal.as_mut() {
            // No record, no step; what already has its temporary name goes back first.
            if let Err(e) = j.aside(&host(old), &host(&tmp)) {
                rollback(&temps, &[]);
                return Err(e);
            }
        }
        crate::journal::fault("rename_phase1");
        if let Err(e) = d.rename(old, &d, &tmp, false) {
            rollback(&temps, &[]);
            return Err(e);
        }
        temps.push(((*old).clone(), tmp));
    }
    let mut finals: Vec<(RawPath, RawPath)> = Vec::new(); // (original, final)
    let mut moved: Vec<RawPath> = Vec::new(); // originals whose temp already moved to final
    for (i, (_, new)) in pairs.iter().enumerate() {
        let (orig, tmp) = &temps[i];
        crate::journal::fault("rename_phase2");
        if let Err(e) = d.rename(tmp, &d, new, false) {
            let left: Vec<(RawPath, RawPath)> = temps.iter().filter(|(o, _)| !moved.contains(o)).cloned().collect();
            rollback(&left, &finals);
            return Err(e);
        }
        moved.push(orig.clone());
        finals.push((orig.clone(), new.clone()));
    }
    let _ = d.sync();
    if let Some(j) = journal.as_mut() {
        for (orig, _) in &temps {
            // All done; without this record a recovery finds nothing to restore either.
            let _ = j.aside_done(&host(orig));
        }
    }
    if let Some(j) = journal {
        j.finish();
    }
    Ok(Applied { done: pairs.iter().map(|(o, n)| (o.clone(), n.clone())).collect(), failed: Vec::new() })
}
