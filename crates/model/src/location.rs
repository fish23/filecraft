//! `Location = Local | Archive | Sandbox | Git` (FC-MOD-01, §5a.2, §17.4) and its tagged JSON form.
//!
//! JSON: every raw path field is either readable UTF-8 (`path`, `entry`, `rel`) or hex of the raw
//! bytes (`path_bytes_hex`, `entry_bytes_hex`, `rel_bytes_hex`), exactly one of the two. The
//! encoder picks the readable form whenever the bytes are valid UTF-8.

use serde_json::{Map, Value, json};

use crate::{ErrorCode, FcError, RawPath, hex};

/// Persistent sandbox ID: 128 bits as 32 lower-case hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SandboxId([u8; 16]);

impl SandboxId {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        SandboxId(bytes)
    }

    /// Accepts exactly 32 lower-case hex digits.
    pub fn parse(s: &str) -> Option<SandboxId> {
        if s.len() != 32 || !s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            return None;
        }
        let v = hex::decode(s)?;
        Some(SandboxId(v.try_into().ok()?))
    }

    pub fn as_hex(&self) -> String {
        hex::encode(&self.0)
    }
}

/// A Git mount (SPEC §17.4): 64 bits as 16 lower-case hex digits, derived from the address.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct GitMountId(u64);

impl GitMountId {
    pub fn from_u64(v: u64) -> Self {
        GitMountId(v)
    }

    /// Accepts exactly 16 lower-case hex digits.
    pub fn parse(s: &str) -> Option<GitMountId> {
        if s.len() != 16 || !s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            return None;
        }
        u64::from_str_radix(s, 16).ok().map(GitMountId)
    }

    pub fn as_u64(&self) -> u64 {
        self.0
    }

    pub fn as_hex(&self) -> String {
        format!("{:016x}", self.0)
    }
}

/// A full Git object id: 40 (SHA-1) or 64 (SHA-256) lower-case hex digits.
fn commit_ok(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Where an entry lives. Nesting is structural; the display string is informative only.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Location {
    Local(RawPath),
    Archive {
        container: Box<Location>,
        entry: RawPath,
    },
    Sandbox {
        id: SandboxId,
        rel: RawPath,
    },
    /// A directory or file in a commit of a Git mount (read-only), boxed so that a location
    /// (and every error carrying one) stays small.
    Git(Box<GitLocation>),
}

/// Where in a Git mount (SPEC §17.4): `commit` is a full object id (40 or 64 lower-case hex
/// digits), `rel` starts with `/` (`/` = the commit's root).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct GitLocation {
    pub mount: GitMountId,
    pub commit: String,
    pub rel: RawPath,
}

impl Location {
    /// `Location::Git` of `mount`, `commit` and `rel`.
    pub fn git(mount: GitMountId, commit: impl Into<String>, rel: RawPath) -> Location {
        Location::Git(Box::new(GitLocation { mount, commit: commit.into(), rel }))
    }
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

/// Writes `field` (UTF-8) or `field_bytes_hex` (raw bytes) into a JSON object.
pub fn put_raw_field(obj: &mut Map<String, Value>, field: &str, path: &RawPath) {
    match path.to_str() {
        Some(s) => obj.insert(field.to_owned(), json!(s)),
        None => obj.insert(format!("{field}_bytes_hex"), json!(hex::encode(path.as_bytes()))),
    };
}

/// Reads `field` or `field_bytes_hex` (exactly one); rejects empty paths and NUL bytes.
pub fn raw_field(obj: &Map<String, Value>, field: &str) -> Result<RawPath, FcError> {
    let hex_field = format!("{field}_bytes_hex");
    let bytes = match (obj.get(field), obj.get(&hex_field)) {
        (Some(Value::String(s)), None) => s.as_bytes().to_vec(),
        (None, Some(Value::String(h))) => hex::decode(h).ok_or_else(|| invalid(format!("{hex_field}: not hex")))?,
        (None, None) => return Err(invalid(format!("missing {field} or {hex_field}"))),
        (Some(_), Some(_)) => return Err(invalid(format!("both {field} and {hex_field} given"))),
        _ => return Err(invalid(format!("{field}: not a string"))),
    };
    if bytes.is_empty() {
        return Err(invalid(format!("{field}: empty path")));
    }
    if bytes.contains(&0) {
        return Err(invalid(format!("{field}: NUL byte")));
    }
    Ok(RawPath::from_bytes(bytes))
}

fn check_keys(obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), FcError> {
    match obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(invalid(format!("unexpected field {k}"))),
        None => Ok(()),
    }
}

impl Location {
    /// Model limit for nested archives; the VFS budget (FC-VFS-03) is stricter.
    pub const MAX_ARCHIVE_DEPTH: usize = 16;

    /// Number of archive levels above the innermost container.
    pub fn archive_depth(&self) -> usize {
        let mut depth = 0;
        let mut cur = self;
        while let Location::Archive { container, .. } = cur {
            depth += 1;
            cur = container;
        }
        depth
    }

    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        match self {
            Location::Local(p) => {
                obj.insert("kind".into(), json!("local"));
                put_raw_field(&mut obj, "path", p);
            }
            Location::Archive { container, entry } => {
                obj.insert("kind".into(), json!("archive"));
                obj.insert("container".into(), container.to_json());
                put_raw_field(&mut obj, "entry", entry);
            }
            Location::Sandbox { id, rel } => {
                obj.insert("kind".into(), json!("sandbox"));
                obj.insert("id".into(), json!(id.as_hex()));
                put_raw_field(&mut obj, "rel", rel);
            }
            Location::Git(g) => {
                let GitLocation { mount, commit, rel } = g.as_ref();
                obj.insert("kind".into(), json!("git"));
                obj.insert("mount".into(), json!(mount.as_hex()));
                obj.insert("commit".into(), json!(commit));
                put_raw_field(&mut obj, "rel", rel);
            }
        }
        Value::Object(obj)
    }

    /// Parses the tagged form. Nesting is walked iteratively, so hostile depth cannot overflow
    /// the stack; deeper than [`Location::MAX_ARCHIVE_DEPTH`] is `LimitExceeded`.
    pub fn from_json(v: &Value) -> Result<Location, FcError> {
        let mut entries = Vec::new();
        let mut cur = v;
        loop {
            let obj = cur.as_object().ok_or_else(|| invalid("location: not an object"))?;
            match obj.get("kind").and_then(Value::as_str) {
                Some("archive") => {
                    check_keys(obj, &["kind", "container", "entry", "entry_bytes_hex"])?;
                    if entries.len() == Self::MAX_ARCHIVE_DEPTH {
                        return Err(FcError::new(ErrorCode::LimitExceeded, "archive nesting too deep"));
                    }
                    entries.push(raw_field(obj, "entry")?);
                    cur = obj.get("container").ok_or_else(|| invalid("archive: missing container"))?;
                }
                Some("local") => {
                    check_keys(obj, &["kind", "path", "path_bytes_hex"])?;
                    let mut loc = Location::Local(raw_field(obj, "path")?);
                    for entry in entries.into_iter().rev() {
                        loc = Location::Archive { container: Box::new(loc), entry };
                    }
                    return Ok(loc);
                }
                Some("sandbox") => {
                    check_keys(obj, &["kind", "id", "rel", "rel_bytes_hex"])?;
                    let id = obj.get("id").and_then(Value::as_str).and_then(SandboxId::parse).ok_or_else(|| invalid("sandbox: invalid id"))?;
                    let mut loc = Location::Sandbox { id, rel: raw_field(obj, "rel")? };
                    for entry in entries.into_iter().rev() {
                        loc = Location::Archive { container: Box::new(loc), entry };
                    }
                    return Ok(loc);
                }
                Some("git") => {
                    check_keys(obj, &["kind", "mount", "commit", "rel", "rel_bytes_hex"])?;
                    let mount =
                        obj.get("mount").and_then(Value::as_str).and_then(GitMountId::parse).ok_or_else(|| invalid("git: invalid mount id"))?;
                    let commit =
                        obj.get("commit").and_then(Value::as_str).filter(|c| commit_ok(c)).ok_or_else(|| invalid("git: invalid commit id"))?;
                    let rel = raw_field(obj, "rel")?;
                    if !rel.as_bytes().starts_with(b"/") {
                        return Err(invalid("git: rel must start with /"));
                    }
                    let mut loc = Location::git(mount, commit, rel);
                    for entry in entries.into_iter().rev() {
                        loc = Location::Archive { container: Box::new(loc), entry };
                    }
                    return Ok(loc);
                }
                _ => return Err(invalid("location: unknown kind")),
            }
        }
    }

    /// Informative, lossy display (U+FFFD for invalid sequences). Never an identity.
    pub fn display(&self) -> String {
        match self {
            Location::Local(p) => p.display_lossy(),
            Location::Archive { container, entry } => format!("{}::{}", container.display(), entry.display_lossy()),
            Location::Sandbox { id, rel } => format!("sandbox://{}/{}", &id.as_hex()[..8], rel.display_lossy()),
            Location::Git(g) => format!("git://{}@{}{}", &g.mount.as_hex()[..8], &g.commit[..8], g.rel.display_lossy()),
        }
    }
}
