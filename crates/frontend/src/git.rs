//! Git in the shared frontend (G.0R step 3, D-28, SPEC §17.4): the "Mount Git" dialog, the
//! read-only indicator of a Git panel and Ctrl+R = `git.fetch`. GUI and TUI only draw this.

use std::collections::BTreeMap;

use filecraft_model::Location;
use serde_json::{Value, json};

use crate::state::{Dialog, Frontend};

/// The indicator texts by (mount, commit); filled from `git.mounts` and `git.refs`, which may
/// start `git`, so never while drawing.
#[derive(Default)]
pub(crate) struct GitLabels(BTreeMap<(String, String), String>);

/// Mount and commit of a Git location.
fn key_of(loc: Option<&Location>) -> Option<(String, String)> {
    match loc? {
        Location::Git(_) => {
            let j = loc?.to_json();
            Some((j["mount"].as_str()?.to_owned(), j["commit"].as_str()?.to_owned()))
        }
        _ => None,
    }
}

/// `refs/heads/main` → `main`, `refs/tags/v1` → `v1`.
fn short_ref(name: &str) -> &str {
    name.strip_prefix("refs/heads/").or_else(|| name.strip_prefix("refs/tags/")).unwrap_or(name)
}

/// "Git (read-only): <address> @ <branches and tags at the commit> <12 hex>".
fn label(url: &str, commit: &str, refs: &Value) -> String {
    let mut names: Vec<&str> = Vec::new();
    let head = refs["head"].as_str();
    for r in refs["refs"].as_array().into_iter().flatten() {
        if r["commit"].as_str() == Some(commit)
            && let Some(n) = r["name"].as_str()
        {
            if Some(n) == head { names.insert(0, short_ref(n)) } else { names.push(short_ref(n)) }
        }
    }
    let short = &commit[..commit.len().min(12)];
    if names.is_empty() { format!("Git (read-only): {url} @ {short}") } else { format!("Git (read-only): {url} @ {} {short}", names.join(", ")) }
}

impl Frontend {
    /// The Git indicator of panel `side`: `None` outside a Git mount.
    pub fn git_label(&self, side: usize) -> Option<String> {
        let key = key_of(self.tab(side).location.as_ref())?;
        Some(self.git_labels.0.get(&key).cloned().unwrap_or_else(|| format!("Git (read-only): {}", &key.1[..key.1.len().min(12)])))
    }

    /// Fills the indicator of every panel that shows a Git commit not yet described.
    pub(crate) fn git_sync(&mut self) {
        for side in 0..2 {
            let Some(key) = key_of(self.tab(side).location.as_ref()) else { continue };
            if self.git_labels.0.contains_key(&key) {
                continue;
            }
            let url = self
                .cmd("git.mounts", json!({}))
                .ok()
                .and_then(|m| m["mounts"].as_array()?.iter().find(|x| x["mount"] == key.0.as_str())?["url"].as_str().map(str::to_owned));
            let refs = self.cmd("git.refs", json!({"mount": key.0})).unwrap_or(Value::Null);
            let text = label(url.as_deref().unwrap_or("?"), &key.1, &refs);
            self.git_labels.0.insert(key, text);
        }
    }

    /// The Git mount the panel `side` shows.
    pub(crate) fn git_mount_of(&self, side: usize) -> Option<String> {
        key_of(self.tab(side).location.as_ref()).map(|k| k.0)
    }

    /// The mount the panel `side` shows (for tests and frontends).
    pub fn git_mount_of_panel(&self, side: usize) -> Option<String> {
        self.git_mount_of(side)
    }

    /// The rows of the commit picker (Alt+C): `{kind, label, commit, detail}`.
    pub fn git_commit_rows(&self) -> Vec<Value> {
        Vec::new()
    }

    /// The rows of Alt+G: the caches, `{mount, url, bytes, mounted}`.
    pub fn git_mount_rows(&self) -> Vec<Value> {
        Vec::new()
    }

    /// The cache quota in bytes (Alt+G).
    pub fn git_quota(&self) -> u64 {
        0
    }

    /// Ctrl+G: an empty "Mount Git" dialog.
    pub(crate) fn git_mount_dialog(&mut self) {
        self.dialog = Some(Dialog::GitMount { url: String::new(), ca_file: String::new(), on_ca: false });
    }

    /// The dialog's Enter: mounts into the active panel; the dialog stays open on an error.
    pub(crate) fn git_mount_submit(&mut self, target: Value, url: &str, ca_file: &str) -> bool {
        let mut p = json!({"target": target, "url": url.trim()});
        if !ca_file.trim().is_empty() {
            p["ca_file"] = json!(ca_file.trim());
        }
        match self.cmd("git.mount", p) {
            Ok(v) => {
                self.git_sync();
                let evicted = v["evicted"].as_array().map_or(0, Vec::len);
                self.status = Some(if evicted > 0 {
                    format!("Mounted {} read-only ({evicted} unused cache(s) removed for the quota)", url.trim())
                } else {
                    format!("Mounted {} read-only", url.trim())
                });
                true
            }
            Err(e) => {
                self.status = Some(e.message);
                false
            }
        }
    }

    /// Ctrl+R on a Git panel: fetch; the panel stays on its commit, the indicator is redone.
    pub(crate) fn git_fetch(&mut self, mount: &str) {
        match self.cmd("git.fetch", json!({"mount": mount})) {
            Ok(v) => {
                self.git_labels.0.retain(|(m, _), _| m != mount);
                self.git_sync();
                let n = v["refs"].as_array().map_or(0, Vec::len);
                self.status = Some(format!("Fetched: {n} branches and tags"));
            }
            Err(e) => self.status = Some(e.message),
        }
    }
}
