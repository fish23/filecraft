//! Paths inside a sandbox (§5a.2): relative to its root, byte-exact, canonical.

use filecraft_model::{ErrorCode, FcError};

/// A path inside a sandbox, relative to its root; `""` is the root. Canonical: no leading or
/// trailing `/`, no empty, `.` or `..` component, no NUL. Not bound to UTF-8.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct VPath(Vec<u8>);

fn invalid(msg: &str) -> FcError {
    FcError::new(ErrorCode::InvalidParams, format!("sandbox path: {msg}"))
}

impl VPath {
    pub fn root() -> VPath {
        VPath(Vec::new())
    }

    /// `""` and `"."` are the root; anything else must be canonical and relative.
    pub fn parse(bytes: &[u8]) -> Result<VPath, FcError> {
        if bytes.is_empty() || bytes == b"." {
            return Ok(VPath::root());
        }
        if bytes.contains(&0) {
            return Err(invalid("NUL byte"));
        }
        if bytes[0] == b'/' {
            return Err(invalid("absolute paths are not allowed"));
        }
        for c in bytes.split(|&b| b == b'/') {
            match c {
                b"" => return Err(invalid("empty component")),
                b"." | b".." => return Err(invalid("`.` and `..` are not allowed")),
                _ => {}
            }
        }
        Ok(VPath(bytes.to_vec()))
    }

    /// From the `rel` of `Location::Sandbox`: `"."` is the root (the JSON form allows no empty
    /// path), otherwise a canonical relative path.
    pub fn from_rel(rel: &filecraft_model::RawPath) -> Result<VPath, FcError> {
        VPath::parse(rel.as_bytes())
    }

    /// The `rel` of `Location::Sandbox` (`"."` for the root).
    pub fn to_rel(&self) -> filecraft_model::RawPath {
        filecraft_model::RawPath::from_bytes(if self.is_root() { b".".to_vec() } else { self.0.clone() })
    }

    pub(crate) fn from_trusted(bytes: Vec<u8>) -> VPath {
        VPath(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn components(&self) -> impl Iterator<Item = &[u8]> {
        self.0.split(|&b| b == b'/').filter(|c| !c.is_empty())
    }

    /// The parent and this path's last component; `None` for the root.
    pub fn split(&self) -> Option<(VPath, &[u8])> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.iter().rposition(|&b| b == b'/') {
            Some(i) => (VPath(self.0[..i].to_vec()), &self.0[i + 1..]),
            None => (VPath::root(), &self.0[..]),
        })
    }

    /// `self/name` for one component `name`.
    pub fn join(&self, name: &[u8]) -> Result<VPath, FcError> {
        if name.is_empty() || name.contains(&b'/') || name.contains(&0) || name == b"." || name == b".." {
            return Err(invalid("invalid name"));
        }
        Ok(VPath(join_bytes(&self.0, name)))
    }

    /// Whether `self` is `dir` or below it (everything is below the root).
    pub fn is_within(&self, dir: &VPath) -> bool {
        dir.is_root() || self.0 == dir.0 || (self.0.starts_with(&dir.0) && self.0.get(dir.0.len()) == Some(&b'/'))
    }

    /// The proper ancestors, root excluded, outermost first.
    pub fn ancestors(&self) -> Vec<VPath> {
        let mut out = Vec::new();
        for (i, &b) in self.0.iter().enumerate() {
            if b == b'/' {
                out.push(VPath(self.0[..i].to_vec()));
            }
        }
        out
    }
}

/// `a/b` (or just `b` when `a` is empty).
pub(crate) fn join_bytes(a: &[u8], b: &[u8]) -> Vec<u8> {
    if a.is_empty() {
        return b.to_vec();
    }
    let mut v = Vec::with_capacity(a.len() + 1 + b.len());
    v.extend_from_slice(a);
    v.push(b'/');
    v.extend_from_slice(b);
    v
}
