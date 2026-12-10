//! ADDON Access Policy (D-31, FC-AP-01–03): the launcher contract `--root`, `--read-root`,
//! `--write-root`, `--restrictive-root`, and the one immutable session policy built from it.
//!
//! * [`AccessArgs::extract`] takes the four flags out of argv (conservative parser, no shell or
//!   JSON reinterpretation) and leaves everything else to the launcher.
//! * [`AccessPolicy::resolve`] validates syntax before any I/O, opens and pins the root, then
//!   walks every grant beneath the root handle one component at a time without following
//!   symlinks (`openat2`, decision 4). Missing grants become pending (decision 7: nothing is
//!   created at start) unless `--restrictive-root`.
//! * Inside, paths stay real host paths under anchored handles; [`VirtualPath`] is what leaves
//!   the engine (decision 1). Grants are stored by virtual path and identity, not as open file
//!   descriptors, so thousands of grants cost no descriptors.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_model::{ErrorCode, FcError, FileIdentity, RawPath};
use filecraft_platform::DirHandle;
use serde_json::{Value, json};

/// Who launched the session. Root-only gives local frontends RW within the root; automation
/// (CLI/MCP) gets nothing without explicit grants (ADDON §2.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaunchKind {
    Local,
    Automation,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Read,
    Write,
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

// ------------------------------------------------------------------------------------------------
// Virtual paths

/// A path inside the session's virtual root: `/` is the root. Components never contain `/` or
/// NUL and are never `.` or `..`. This is the only path form that may leave the engine of a
/// restricted session (decision 1).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct VirtualPath(Vec<Vec<u8>>);

impl VirtualPath {
    pub fn root() -> VirtualPath {
        VirtualPath(Vec::new())
    }

    /// Parses `/a/b` or `a/b` (both from the virtual root). Empty and `.` components are dropped;
    /// a `..` component is refused before any normalisation (FC-AP-03 point 1).
    pub fn parse(bytes: &[u8]) -> Result<VirtualPath, FcError> {
        if bytes.contains(&0) {
            return Err(invalid("NUL byte in path"));
        }
        let mut comps = Vec::new();
        for c in bytes.split(|&b| b == b'/') {
            match c {
                b"" | b"." => {}
                b".." => return Err(invalid("`..` components are not allowed")),
                c => comps.push(c.to_vec()),
            }
        }
        Ok(VirtualPath(comps))
    }

    pub fn components(&self) -> &[Vec<u8>] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `self` is `other` or lies below it (component-wise, never a text prefix).
    pub fn starts_with(&self, other: &VirtualPath) -> bool {
        self.0.len() >= other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a == b)
    }

    pub fn join(&self, name: &[u8]) -> Result<VirtualPath, FcError> {
        if name.is_empty() || name.contains(&b'/') || name.contains(&0) || name == b"." || name == b".." {
            return Err(invalid("not a single entry name"));
        }
        let mut v = self.0.clone();
        v.push(name.to_vec());
        Ok(VirtualPath(v))
    }

    pub fn parent(&self) -> Option<VirtualPath> {
        let (_, rest) = self.0.split_last()?;
        Some(VirtualPath(rest.to_vec()))
    }

    /// The raw bytes, `/`-separated, starting with `/`.
    pub fn to_bytes(&self) -> Vec<u8> {
        if self.0.is_empty() {
            return b"/".to_vec();
        }
        let mut out = Vec::new();
        for c in &self.0 {
            out.push(b'/');
            out.extend_from_slice(c);
        }
        out
    }
}

impl std::fmt::Display for VirtualPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.to_bytes()))
    }
}

// ------------------------------------------------------------------------------------------------
// Parser (FC-AP-01)

const ROOT: &str = "--root";
const READ: &str = "--read-root";
const WRITE: &str = "--write-root";
const RESTRICTIVE: &str = "--restrictive-root";

/// The four access flags as given, before any filesystem access.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct AccessArgs {
    root: Option<OsString>,
    read: Option<Vec<OsString>>,
    write: Option<Vec<OsString>>,
    restrictive: Option<bool>,
}

/// An option token: `-x`, `--x`; a lone `-` is a value.
fn is_option(a: &OsStr) -> bool {
    let b = a.as_bytes();
    b.len() > 1 && b[0] == b'-'
}

fn split_eq(a: &OsStr) -> (&[u8], Option<OsString>) {
    let b = a.as_bytes();
    match b.iter().position(|&c| c == b'=') {
        Some(i) => (&b[..i], Some(OsString::from_vec(b[i + 1..].to_vec()))),
        None => (b, None),
    }
}

fn takes_value(n: &OsString) -> bool {
    !is_option(n) && n != "--"
}

impl AccessArgs {
    /// Takes the access flags out of `args`; everything else is returned in order for the
    /// launcher. `--root` takes exactly one value; `--read-root`/`--write-root` take values up to
    /// the next option or `--` (which is passed on). After `--` nothing is parsed.
    pub fn extract(args: Vec<OsString>) -> Result<(AccessArgs, Vec<OsString>), FcError> {
        let known = [ROOT, READ, WRITE, RESTRICTIVE];
        let mut out = AccessArgs::default();
        let mut rest = Vec::new();
        let mut it = args.into_iter().peekable();
        while let Some(a) = it.next() {
            if a == "--" {
                rest.push(a);
                rest.extend(it);
                break;
            }
            let (name, eq) = split_eq(&a);
            let name = String::from_utf8_lossy(name).into_owned();
            if !known.contains(&name.as_str()) {
                if known.iter().any(|k| name.starts_with(k)) {
                    return Err(invalid(format!("unknown option {name} (did you mean one of {}?)", known.join(", "))));
                }
                rest.push(a);
                continue;
            }
            match name.as_str() {
                ROOT => {
                    if out.root.is_some() {
                        return Err(invalid("--root may be given only once"));
                    }
                    let v = match eq {
                        Some(v) => v,
                        None => it.next_if(takes_value).ok_or_else(|| invalid("--root needs exactly one directory"))?,
                    };
                    out.root = Some(v);
                }
                READ | WRITE => {
                    let mut vals = Vec::new();
                    match eq {
                        Some(v) => vals.push(v),
                        None => {
                            while let Some(v) = it.next_if(takes_value) {
                                vals.push(v);
                            }
                        }
                    }
                    if vals.is_empty() {
                        return Err(invalid(format!("{name} needs at least one value (\"\" for none, '*' for the whole root)")));
                    }
                    let slot = if name == READ { &mut out.read } else { &mut out.write };
                    slot.get_or_insert_with(Vec::new).extend(vals);
                }
                _ => {
                    let value = match eq.as_ref().map(|v| v.as_bytes()) {
                        None | Some(b"true" | b"1") => true,
                        Some(b"false" | b"0") => false,
                        Some(other) => {
                            return Err(invalid(format!("{RESTRICTIVE}={} is not a boolean (true, 1, false, 0)", String::from_utf8_lossy(other))));
                        }
                    };
                    if out.restrictive.is_some_and(|old| old != value) {
                        return Err(invalid(format!("{RESTRICTIVE} given with conflicting values")));
                    }
                    out.restrictive = Some(value);
                }
            }
        }
        Ok((out, rest))
    }

    /// Whether any of the four flags was given.
    pub fn is_present(&self) -> bool {
        self.root.is_some() || self.read.is_some() || self.write.is_some() || self.restrictive.is_some()
    }

    pub fn read_values(&self) -> Option<&[OsString]> {
        self.read.as_deref()
    }

    pub fn write_values(&self) -> Option<&[OsString]> {
        self.write.as_deref()
    }
}

// ------------------------------------------------------------------------------------------------
// Policy (FC-AP-02/03)

/// One granted subtree. `identity`: the granted directory, or for a pending grant its deepest
/// existing ancestor (pinned for materialisation in AP.B).
#[derive(Clone, Debug)]
struct Grant {
    path: VirtualPath,
    identity: FileIdentity,
    pending: bool,
}

#[derive(Clone, Debug)]
enum GrantSet {
    None,
    All,
    Paths(Vec<Grant>),
}

impl GrantSet {
    fn covers(&self, p: &VirtualPath) -> bool {
        match self {
            GrantSet::None => false,
            GrantSet::All => true,
            GrantSet::Paths(g) => g.iter().any(|g| p.starts_with(&g.path)),
        }
    }

    fn json(&self) -> Value {
        match self {
            GrantSet::None => json!({"mode": "none", "paths": []}),
            GrantSet::All => json!({"mode": "all_within_root", "paths": []}),
            GrantSet::Paths(g) => json!({
                "mode": "paths",
                "paths": g.iter().map(|g| json!({"path": g.path.to_string(), "pending": g.pending})).collect::<Vec<_>>(),
            }),
        }
    }
}

/// A grant as shown to frontends and inspect.
#[derive(Clone, Debug, PartialEq)]
pub struct GrantInfo {
    pub path: VirtualPath,
    pub pending: bool,
    /// The granted directory, or for a pending grant its deepest existing ancestor.
    pub identity: FileIdentity,
}

/// The immutable, authorised policy of one session. Built only by a trusted launcher from argv,
/// never from a request payload (FC-AP-04); there is no setter.
#[derive(Debug)]
pub struct AccessPolicy {
    kind: LaunchKind,
    root_host: PathBuf,
    root: Arc<DirHandle>,
    root_identity: FileIdentity,
    read: GrantSet,
    write: GrantSet,
    restrictive: bool,
    restrictive_given: bool,
    warnings: Vec<String>,
}

/// A grant value before filesystem access.
enum Spec {
    Star,
    Empty,
    Path(VirtualPath),
}

/// Lexical components of a host path; `..` is refused.
fn host_components(path: &[u8]) -> Result<Vec<Vec<u8>>, FcError> {
    Ok(VirtualPath::parse(path)?.0)
}

impl AccessPolicy {
    /// Validates and opens. `Ok(None)` when no access flag was given (standard mode).
    pub fn resolve(args: &AccessArgs, cwd: &Path, kind: LaunchKind) -> Result<Option<AccessPolicy>, FcError> {
        let Some(root_arg) = &args.root else {
            if args.is_present() {
                return Err(invalid(format!("{READ}, {WRITE} and {RESTRICTIVE} need an explicit {ROOT}")));
            }
            return Ok(None);
        };
        // Syntax first, before any I/O.
        let raw = root_arg.as_bytes();
        if raw.is_empty() {
            return Err(invalid("--root: empty path"));
        }
        if raw == b"*" {
            return Err(invalid("--root: `*` is not a wildcard here; give a directory"));
        }
        let rel = host_components(raw).map_err(|e| invalid(format!("--root: {}", e.message)))?;
        let mut comps = if raw[0] == b'/' { Vec::new() } else { host_components(cwd.as_os_str().as_bytes())? };
        comps.extend(rel);
        let root_host = PathBuf::from(OsString::from_vec(VirtualPath(comps.clone()).to_bytes()));
        let read = args.read.as_deref().map(|v| Self::specs(v, READ, &comps, &root_host)).transpose()?;
        let write = args.write.as_deref().map(|v| Self::specs(v, WRITE, &comps, &root_host)).transpose()?;
        let restrictive = args.restrictive.unwrap_or(false);

        // Open and pin the root; the user's own choice of root may go through symlinks.
        let root = DirHandle::open(&RawPath::from_bytes(root_host.as_os_str().as_bytes().to_vec()))
            .map_err(|e| invalid(format!("--root {}: not an existing directory ({})", root_host.display(), e.code.as_str())))?;
        let root_identity = root.identity().map_err(|e| invalid(format!("--root: {}", e.message)))?;

        let mut warnings = Vec::new();
        let (read, write) = match (read, write) {
            (None, None) => match kind {
                LaunchKind::Local => (GrantSet::None, GrantSet::All),
                LaunchKind::Automation => (GrantSet::None, GrantSet::None),
            },
            (r, w) => (
                Self::anchor(r, READ, &root, root_identity, restrictive, &mut warnings)?,
                Self::anchor(w, WRITE, &root, root_identity, restrictive, &mut warnings)?,
            ),
        };
        Ok(Some(AccessPolicy {
            kind,
            root_host,
            root: Arc::new(root),
            root_identity,
            read,
            write,
            restrictive,
            restrictive_given: args.restrictive.is_some(),
            warnings,
        }))
    }

    /// Classifies the values of one flag; specials do not mix with paths or each other.
    fn specs(values: &[OsString], flag: &str, root: &[Vec<u8>], root_host: &Path) -> Result<Vec<Spec>, FcError> {
        let canonical = std::fs::canonicalize(root_host).ok().and_then(|c| host_components(c.as_os_str().as_bytes()).ok());
        let mut out = Vec::new();
        for v in values {
            let b = v.as_bytes();
            let spec = match b {
                b"*" => Spec::Star,
                b"" => Spec::Empty,
                _ => {
                    let comps = host_components(b).map_err(|e| invalid(format!("{flag} {}: {}", v.to_string_lossy(), e.message)))?;
                    let rel = if b[0] == b'/' {
                        let strip = |prefix: &[Vec<u8>]| {
                            (comps.len() >= prefix.len() && comps[..prefix.len()] == *prefix).then(|| comps[prefix.len()..].to_vec())
                        };
                        strip(root)
                            .or_else(|| canonical.as_deref().and_then(strip))
                            .ok_or_else(|| invalid(format!("{flag} {}: outside --root", v.to_string_lossy())))?
                    } else {
                        comps
                    };
                    Spec::Path(VirtualPath(rel))
                }
            };
            out.push(spec);
        }
        let stars = out.iter().filter(|s| matches!(s, Spec::Star)).count();
        let empties = out.iter().filter(|s| matches!(s, Spec::Empty)).count();
        let paths = out.len() - stars - empties;
        if (stars > 0 && empties > 0) || ((stars > 0 || empties > 0) && paths > 0) {
            return Err(invalid(format!("{flag}: `*` and \"\" stand alone; they combine neither with each other nor with paths")));
        }
        Ok(out)
    }

    /// Walks each path grant beneath the root handle, one component at a time, never following a
    /// symlink. Missing → pending (or an error with `--restrictive-root`); anything else that is
    /// not a reachable directory (a file, a symlink, permission denied, I/O) is an error.
    fn anchor(
        specs: Option<Vec<Spec>>,
        flag: &str,
        root: &DirHandle,
        root_identity: FileIdentity,
        restrictive: bool,
        warnings: &mut Vec<String>,
    ) -> Result<GrantSet, FcError> {
        let Some(specs) = specs else { return Ok(GrantSet::None) };
        if specs.iter().any(|s| matches!(s, Spec::Star)) {
            return Ok(GrantSet::All);
        }
        let mut paths: Vec<VirtualPath> = specs
            .into_iter()
            .filter_map(|s| match s {
                Spec::Path(p) => Some(p),
                _ => None,
            })
            .collect();
        if paths.is_empty() {
            return Ok(GrantSet::None);
        }
        if paths.iter().any(VirtualPath::is_root) {
            return Ok(GrantSet::All);
        }
        paths.sort();
        paths.dedup();
        let mut grants = Vec::with_capacity(paths.len());
        for path in paths {
            let mut cur: Option<DirHandle> = None;
            let mut identity = root_identity;
            let mut pending = false;
            for c in &path.0 {
                let dir = cur.as_ref().unwrap_or(root);
                match dir.open_dir_nofollow(&RawPath::from_bytes(c.clone())) {
                    Ok(h) => {
                        identity = h.identity()?;
                        cur = Some(h);
                    }
                    Err(e) if e.code == ErrorCode::NotFound => {
                        pending = true;
                        break;
                    }
                    Err(e) => {
                        let why = match e.code {
                            ErrorCode::NotADirectory => "not a directory".to_owned(),
                            ErrorCode::PolicyDenied => "goes through a symbolic link".to_owned(),
                            ErrorCode::PermissionDenied => "permission denied".to_owned(),
                            other => format!("unreachable ({})", other.as_str()),
                        };
                        return Err(invalid(format!("{flag} .{path}: {why}")));
                    }
                }
            }
            if pending {
                if restrictive {
                    return Err(invalid(format!("{flag} .{path}: does not exist ({RESTRICTIVE})")));
                }
                let then = if flag == WRITE { "it is created on the first write into it" } else { "nothing is readable there until it appears" };
                warnings.push(format!("{flag} .{path} does not exist yet; {then}"));
            }
            grants.push(Grant { path, identity, pending });
        }
        Ok(GrantSet::Paths(grants))
    }

    /// Whether `access` is granted at `p` (W implies R; subtrees inherit).
    pub fn allows(&self, access: Access, p: &VirtualPath) -> bool {
        match access {
            Access::Write => self.write.covers(p),
            Access::Read => self.read.covers(p) || self.write.covers(p),
        }
    }

    fn grant_paths(&self) -> impl Iterator<Item = &VirtualPath> {
        [&self.read, &self.write].into_iter().flat_map(|s| match s {
            GrantSet::Paths(g) => g.iter().map(|g| &g.path).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
    }

    /// Readable, or a synthetic ancestor of a grant (navigation only, ADDON §2).
    pub fn navigable(&self, p: &VirtualPath) -> bool {
        self.allows(Access::Read, p) || self.grant_paths().any(|g| g.starts_with(p))
    }

    /// `None`: `p` is readable and lists for real. `Some(names)`: a synthetic ancestor showing only
    /// the next components of the grants below it (empty when `p` is not navigable at all).
    pub fn visible_children(&self, p: &VirtualPath) -> Option<Vec<Vec<u8>>> {
        if self.allows(Access::Read, p) {
            return None;
        }
        let depth = p.0.len();
        let mut names: Vec<Vec<u8>> = self.grant_paths().filter(|g| g.0.len() > depth && g.starts_with(p)).map(|g| g.0[depth].clone()).collect();
        names.sort();
        names.dedup();
        Some(names)
    }

    pub fn kind(&self) -> LaunchKind {
        self.kind
    }

    /// The real root as chosen at start (local human detail only; never sent to automation).
    pub fn root_host(&self) -> PathBuf {
        self.root_host.clone()
    }

    pub fn root_identity(&self) -> FileIdentity {
        self.root_identity
    }

    /// The pinned root directory (AP.B resolves every access beneath it).
    pub fn root_handle(&self) -> &Arc<DirHandle> {
        &self.root
    }

    pub fn restrictive(&self) -> bool {
        self.restrictive
    }

    /// Whether `--restrictive-root` was given at all (independent of its value).
    pub fn restrictive_given(&self) -> bool {
        self.restrictive_given
    }

    /// The explicit grants of one kind (write grants are not repeated under read).
    pub fn grants(&self, access: Access) -> Vec<GrantInfo> {
        let set = if access == Access::Read { &self.read } else { &self.write };
        match set {
            GrantSet::Paths(g) => g.iter().map(|g| GrantInfo { path: g.path.clone(), pending: g.pending, identity: g.identity }).collect(),
            _ => Vec::new(),
        }
    }

    /// Start-up warnings (pending grants), with virtual paths only.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Structured snapshot for the indicator and inspect. `redact`: automation form, without the
    /// host root (FC-AP-06).
    pub fn to_json(&self, redact: bool) -> Value {
        json!({
            "root": if redact { "/".to_owned() } else { self.root_host.to_string_lossy().into_owned() },
            "restrictive_root": self.restrictive,
            "read": self.read.json(),
            "write": self.write.json(),
            "write_implies_read": true,
            "launch": match self.kind { LaunchKind::Local => "local", LaunchKind::Automation => "automation" },
        })
    }
}
