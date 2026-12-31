//! Paths in FileCraft's own form: bytes, `/` between names, one root `/`. The same on every
//! system (Windows: `/C:/Users`, see `filecraft_winfs::path`).

use filecraft_model::{ErrorCode, FcError, RawPath};

/// `base/name` for a single entry name (no separators in `name`).
pub fn join(base: &RawPath, name: &RawPath) -> Result<RawPath, FcError> {
    let n = name.as_bytes();
    if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
    }
    let mut v = base.as_bytes().to_vec();
    if v.last() != Some(&b'/') {
        v.push(b'/');
    }
    v.extend_from_slice(n);
    Ok(RawPath::from_bytes(v))
}

/// Parent directory and the last component of an absolute path; `None` at `/`.
pub fn split_parent(path: &RawPath) -> Option<(RawPath, RawPath)> {
    let comps = components(path.as_bytes()).ok()?;
    let (last, rest) = comps.split_last()?;
    let mut parent = b"/".to_vec();
    parent.extend_from_slice(&rest.join(&b'/'));
    Some((RawPath::from_bytes(parent), RawPath::from_bytes(last.to_vec())))
}

/// Hidden by Linux convention: the name starts with a dot.
pub fn is_hidden(name: &RawPath) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

/// Path components, skipping empty and `.` ones. `Err` on `..` (never resolved lexically).
fn components(bytes: &[u8]) -> Result<Vec<&[u8]>, FcError> {
    let mut out = Vec::new();
    for c in bytes.split(|&b| b == b'/') {
        match c {
            b"" | b"." => {}
            b".." => return Err(FcError::new(ErrorCode::OutsideRoot, "`..` components are not allowed")),
            c => out.push(c),
        }
    }
    Ok(out)
}

pub(crate) fn require_absolute(path: &RawPath) -> Result<(), FcError> {
    if path.as_bytes().first() == Some(&b'/') { Ok(()) } else { Err(FcError::new(ErrorCode::InvalidParams, "an absolute path is required")) }
}

pub(crate) fn single_name(name: &RawPath) -> Result<&[u8], FcError> {
    let n = name.as_bytes();
    if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a single entry name"));
    }
    Ok(n)
}
