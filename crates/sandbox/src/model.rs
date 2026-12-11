//! The sandbox index (§5a.2): what differs from the base, keyed by sandbox path. A path without
//! a node shows the base entry at the same place below its nearest ancestor's base origin.
//!
//! Invariant: every node's proper ancestors have nodes (they are materialized when a change is
//! recorded), so a node never depends on the base still holding the directories above it, and a
//! path without a node has no nodes below it.
//!
//! [`Model::apply`] is the only way the index changes, live and in replay alike: it reads
//! nothing but the record, so replaying the journal rebuilds exactly what was confirmed.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::record::{hex, unhex};
use crate::vpath::{VPath, join_bytes};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Node {
    /// A directory. `from`: the base directory whose entries show through (`None`: one made in
    /// the sandbox, opaque); `mode`/`mtime_ns` only matter for one made in the sandbox.
    Dir { from: Option<Vec<u8>>, mode: u32, mtime_ns: i128 },
    /// A file whose content is the overlay blob `blob`.
    File { blob: u64, size: u64, mode: u32, mtime_ns: i128 },
    /// A base entry that is not a directory (file, symlink, special), shown under another name.
    Base { from: Vec<u8> },
    /// Deleted: hides the base entry at this place.
    Gone,
}

#[derive(Default)]
pub(crate) struct Model {
    pub nodes: BTreeMap<Vec<u8>, Node>,
    /// Base entries as first seen by a change (O-SB-03), keyed by base path.
    pub fingerprints: BTreeMap<Vec<u8>, Value>,
    pub generation: u64,
    /// An upper estimate of the compacted index in bytes, kept up to date with every node, so
    /// the quota can count the index before it is written (§5a.5).
    pub est_bytes: u64,
}

/// Upper estimate of one node in the compacted index (hex paths, field names, numbers).
fn cost(k: &[u8], n: &Node) -> u64 {
    let p = 2 * k.len() as u64 + 16;
    p + match n {
        Node::Dir { from, .. } => 64 + from.as_ref().map_or(0, |f| 2 * f.len() as u64 + 10),
        Node::File { .. } => 128,
        Node::Base { from } => 32 + 2 * from.len() as u64,
        Node::Gone => 24,
    }
}

/// Upper estimate of one fingerprint in the compacted index.
fn fp_cost(k: &[u8]) -> u64 {
    2 * k.len() as u64 + 200
}

/// Blobs no longer referenced after a change (the caller removes them).
pub(crate) type Freed = Vec<u64>;

impl Model {
    /// Every change of `nodes` goes through `put`/`del`, which keep `est_bytes`.
    fn put(&mut self, k: Vec<u8>, n: Node) -> Option<Node> {
        self.est_bytes += cost(&k, &n);
        let old = self.nodes.insert(k.clone(), n);
        if let Some(o) = &old {
            self.est_bytes = self.est_bytes.saturating_sub(cost(&k, o));
        }
        old
    }

    fn del(&mut self, k: &[u8]) -> Option<Node> {
        let old = self.nodes.remove(k);
        if let Some(o) = &old {
            self.est_bytes = self.est_bytes.saturating_sub(cost(k, o));
        }
        old
    }

    pub fn node(&self, p: &VPath) -> Option<&Node> {
        self.nodes.get(p.as_bytes())
    }

    /// The base directory showing through at `dir` (which must be a directory with a node, or
    /// the root): `None` for a directory made in the sandbox.
    pub fn dir_origin(&self, dir: &VPath) -> Option<Vec<u8>> {
        if dir.is_root() {
            return Some(Vec::new());
        }
        match self.node(dir) {
            Some(Node::Dir { from, .. }) => from.clone(),
            _ => None,
        }
    }

    /// Where the base entry for `p` would be, from the nodes alone: the nearest ancestor with a
    /// node (or the root) and the rest of the path. `None` when an ancestor is opaque or not a
    /// directory.
    pub fn base_path_of(&self, p: &VPath) -> Option<Vec<u8>> {
        let mut origin = Vec::new();
        let mut cur = VPath::root();
        for c in p.components() {
            cur = VPath::from_trusted(join_bytes(cur.as_bytes(), c));
            match self.node(&cur) {
                Some(Node::Dir { from, .. }) => origin = from.clone()?,
                Some(Node::Base { from }) if cur == *p => return Some(from.clone()),
                Some(_) => return None,
                None => origin = join_bytes(&origin, c),
            }
        }
        Some(origin)
    }

    /// The base entry that `p` would show without a node of its own: its name below the base
    /// origin of its parent (`None` under a directory made in the sandbox). A node at `p` that
    /// shows something else hides this entry.
    pub fn natural(&self, p: &VPath) -> Option<Vec<u8>> {
        let (parent, name) = p.split()?;
        self.dir_origin(&parent).map(|o| join_bytes(&o, name))
    }

    /// Gives every proper ancestor of `p` a node (base directories showing through).
    fn materialize(&mut self, p: &VPath) {
        for a in p.ancestors() {
            if self.nodes.contains_key(a.as_bytes()) {
                continue;
            }
            let from = a.split().and_then(|(parent, name)| self.dir_origin(&parent).map(|o| join_bytes(&o, name)));
            self.put(a.as_bytes().to_vec(), Node::Dir { from, mode: 0o755, mtime_ns: 0 });
        }
    }

    /// Removes the nodes strictly below `p`; returns them (keys relative to `p`).
    fn take_below(&mut self, p: &VPath) -> Vec<(Vec<u8>, Node)> {
        let mut prefix = p.as_bytes().to_vec();
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        let keys: Vec<Vec<u8>> = self.nodes.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, _)| k.clone()).collect();
        keys.into_iter().filter_map(|k| self.del(&k).map(|n| (k[prefix.len()..].to_vec(), n))).collect()
    }

    /// Hides `p` (a tombstone where the base could show something, otherwise no node).
    fn hide(&mut self, p: &VPath) {
        let shows_base = p.split().is_some_and(|(parent, _)| self.dir_origin(&parent).is_some());
        if shows_base {
            self.put(p.as_bytes().to_vec(), Node::Gone);
        } else {
            self.del(p.as_bytes());
        }
    }

    /// Applies one confirmed record. Never touches the file system.
    pub fn apply(&mut self, r: &Value) -> Result<Freed, String> {
        let g = r.get("g").and_then(Value::as_u64).ok_or("record without g")?;
        let path = |k: &str| -> Result<VPath, String> {
            let bytes = r.get(k).and_then(Value::as_str).and_then(unhex).ok_or_else(|| format!("record without {k}"))?;
            VPath::parse(&bytes).map_err(|e| e.message)
        };
        let num = |k: &str| r.get(k).and_then(Value::as_u64).ok_or_else(|| format!("record without {k}"));
        let ns = |k: &str| r.get(k).and_then(Value::as_i64).map(i128::from).ok_or_else(|| format!("record without {k}"));
        let mut freed = Vec::new();
        let mut free = |n: Option<Node>| {
            if let Some(Node::File { blob, .. }) = n {
                freed.push(blob);
            }
        };
        match r.get("op").and_then(Value::as_str) {
            Some("write") => {
                let p = path("p")?;
                self.materialize(&p);
                let mode = u32::try_from(num("mode")?).map_err(|_| "bad mode")?;
                let node = Node::File { blob: num("blob")?, size: num("size")?, mode, mtime_ns: ns("mtime")? };
                let old = self.put(p.as_bytes().to_vec(), node);
                free(old);
            }
            Some("mkdir") => {
                let p = path("p")?;
                self.materialize(&p);
                let old = self.put(p.as_bytes().to_vec(), Node::Dir { from: None, mode: 0o755, mtime_ns: ns("mtime")? });
                free(old);
            }
            Some("remove") => {
                let p = path("p")?;
                self.materialize(&p);
                for (_, n) in self.take_below(&p) {
                    free(Some(n));
                }
                free(self.nodes.get(p.as_bytes()).cloned());
                self.hide(&p);
            }
            Some("rename") => {
                let (from, to) = (path("from")?, path("to")?);
                if to.is_within(&from) {
                    return Err("rename into itself".into());
                }
                self.materialize(&from);
                self.materialize(&to);
                let node = match self.del(from.as_bytes()) {
                    Some(n) => n,
                    None => {
                        let base = self.base_path_of(&from).ok_or("rename of an entry without a base origin")?;
                        match r.get("kind").and_then(Value::as_str) {
                            Some("dir") => Node::Dir { from: Some(base), mode: 0o755, mtime_ns: 0 },
                            _ => Node::Base { from: base },
                        }
                    }
                };
                let below = self.take_below(&from);
                let old = self.put(to.as_bytes().to_vec(), node);
                free(old);
                for (rel, n) in below {
                    self.put(join_bytes(to.as_bytes(), &rel), n);
                }
                self.hide(&from);
            }
            Some("renames") => {
                let list = r.get("pairs").and_then(Value::as_array).ok_or("record without pairs")?;
                let mut pairs = Vec::new();
                for x in list {
                    let p = |k: &str| -> Result<VPath, String> {
                        let b = x.get(k).and_then(Value::as_str).and_then(unhex).ok_or_else(|| format!("pair without {k}"))?;
                        VPath::parse(&b).map_err(|e| e.message)
                    };
                    pairs.push((p("from")?, p("to")?, x.get("kind").and_then(Value::as_str).unwrap_or("entry").to_owned()));
                }
                for (from, to, _) in &pairs {
                    self.materialize(from);
                    self.materialize(to);
                }
                // Take every source out (with what lies below it) before anything is put back.
                let mut moving = Vec::new();
                for (from, to, kind) in &pairs {
                    let node = match self.del(from.as_bytes()) {
                        Some(n) => n,
                        None => {
                            let base = self.base_path_of(from).ok_or("rename of an entry without a base origin")?;
                            match kind.as_str() {
                                "dir" => Node::Dir { from: Some(base), mode: 0o755, mtime_ns: 0 },
                                _ => Node::Base { from: base },
                            }
                        }
                    };
                    let below = self.take_below(from);
                    moving.push((to.clone(), node, below));
                }
                let targets: Vec<&VPath> = pairs.iter().map(|(_, t, _)| t).collect();
                for (from, _, _) in &pairs {
                    if !targets.contains(&from) {
                        self.hide(from);
                    }
                }
                for (to, node, below) in moving {
                    let old = self.put(to.as_bytes().to_vec(), node);
                    free(old);
                    for (rel, n) in below {
                        self.put(join_bytes(to.as_bytes(), &rel), n);
                    }
                }
            }
            other => return Err(format!("unknown record op {other:?}")),
        }
        if let Some(Value::Object(fps)) = r.get("fp") {
            for (k, v) in fps {
                if let Some(b) = unhex(k)
                    && !self.fingerprints.contains_key(&b)
                {
                    self.est_bytes += fp_cost(&b);
                    self.fingerprints.insert(b, v.clone());
                }
            }
        }
        self.generation = g;
        Ok(freed)
    }

    /// Blobs referenced by file nodes.
    pub fn blobs(&self) -> std::collections::BTreeSet<u64> {
        self.nodes.values().filter_map(|n| if let Node::File { blob, .. } = n { Some(*blob) } else { None }).collect()
    }

    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = self
            .nodes
            .iter()
            .map(|(k, n)| {
                let mut o = Map::new();
                o.insert("p".into(), json!(hex(k)));
                match n {
                    Node::Dir { from, mode, mtime_ns } => {
                        o.insert("t".into(), json!("dir"));
                        if let Some(f) = from {
                            o.insert("from".into(), json!(hex(f)));
                        }
                        o.insert("mode".into(), json!(mode));
                        o.insert("mtime".into(), json!(i64::try_from(*mtime_ns).unwrap_or(0)));
                    }
                    Node::File { blob, size, mode, mtime_ns } => {
                        o.insert("t".into(), json!("file"));
                        o.insert("blob".into(), json!(blob));
                        o.insert("size".into(), json!(size));
                        o.insert("mode".into(), json!(mode));
                        o.insert("mtime".into(), json!(i64::try_from(*mtime_ns).unwrap_or(0)));
                    }
                    Node::Base { from } => {
                        o.insert("t".into(), json!("base"));
                        o.insert("from".into(), json!(hex(from)));
                    }
                    Node::Gone => {
                        o.insert("t".into(), json!("gone"));
                    }
                }
                Value::Object(o)
            })
            .collect();
        let fps: Map<String, Value> = self.fingerprints.iter().map(|(k, v)| (hex(k), v.clone())).collect();
        json!({"schema": 1, "generation": self.generation, "nodes": nodes, "fp": fps})
    }

    pub fn from_json(v: &Value) -> Option<Model> {
        if v.get("schema")?.as_u64()? != 1 {
            return None;
        }
        let mut m = Model { generation: v.get("generation")?.as_u64()?, ..Model::default() };
        for n in v.get("nodes")?.as_array()? {
            let p = unhex(n.get("p")?.as_str()?)?;
            let from = || n.get("from").and_then(Value::as_str).and_then(unhex);
            let mode = || n.get("mode").and_then(Value::as_u64).and_then(|m| u32::try_from(m).ok());
            let mtime = || n.get("mtime").and_then(Value::as_i64).map(i128::from);
            let node = match n.get("t")?.as_str()? {
                "dir" => Node::Dir { from: from(), mode: mode()?, mtime_ns: mtime()? },
                "file" => Node::File { blob: n.get("blob")?.as_u64()?, size: n.get("size")?.as_u64()?, mode: mode()?, mtime_ns: mtime()? },
                "base" => Node::Base { from: from()? },
                "gone" => Node::Gone,
                _ => return None,
            };
            m.put(p, node);
        }
        for (k, fp) in v.get("fp")?.as_object()? {
            let k = unhex(k)?;
            m.est_bytes += fp_cost(&k);
            m.fingerprints.insert(k, fp.clone());
        }
        Some(m)
    }
}
