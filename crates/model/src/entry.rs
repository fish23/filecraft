//! Directory entries with explicit Unknown/Error metadata (FC-MOD-02).

use serde_json::{Map, Value, json};

use crate::{ErrorCode, RawPath, hex};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Dir => "dir",
            EntryKind::Symlink => "symlink",
            EntryKind::Other => "other",
        }
    }
}

/// A metadata value that may be unknown or failed to read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field<T> {
    Known(T),
    Unknown,
    Error(ErrorCode),
}

impl<T: Copy> Field<T> {
    pub fn known(self) -> Option<T> {
        match self {
            Field::Known(v) => Some(v),
            _ => None,
        }
    }
}

impl<T: Copy + Into<Value>> Field<T> {
    fn to_json(self) -> Value {
        match self {
            Field::Known(v) => json!({"known": v.into()}),
            Field::Unknown => json!("unknown"),
            Field::Error(code) => json!({"error": code.as_str()}),
        }
    }
}

/// Device and inode (or platform equivalent). Not a permanent identity: destructive actions
/// revalidate (FC-MOD-02).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FileIdentity {
    pub dev: u64,
    pub ino: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// The raw entry name (a single component, platform-encoded bytes).
    pub name: RawPath,
    pub kind: EntryKind,
    pub size: Field<u64>,
    /// Modification time in nanoseconds since the Unix epoch.
    pub modified_ns: Field<i128>,
    pub mode: Field<u32>,
    pub identity: Option<FileIdentity>,
}

impl Entry {
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        match self.name.to_str() {
            Some(s) => obj.insert("name".into(), json!(s)),
            None => obj.insert("name_bytes_hex".into(), json!(hex::encode(self.name.as_bytes()))),
        };
        obj.insert("kind".into(), json!(self.kind.as_str()));
        obj.insert("size".into(), self.size.to_json());
        // i128 is not a JSON number type; nanoseconds since 1970 fit in i64 until 2262.
        let modified = match self.modified_ns {
            Field::Known(ns) => match i64::try_from(ns) {
                Ok(v) => Field::Known(v),
                Err(_) => Field::Unknown,
            },
            Field::Unknown => Field::Unknown,
            Field::Error(c) => Field::Error(c),
        };
        obj.insert("modified_ns".into(), modified.to_json());
        obj.insert("mode".into(), self.mode.to_json());
        if let Some(id) = self.identity {
            obj.insert("identity".into(), json!({"dev": id.dev, "ino": id.ino}));
        }
        Value::Object(obj)
    }
}
