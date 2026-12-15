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

/// What the Git dialogs show, read when they open (git runs then, never while drawing or typing):
/// the commit picker's refs and commits (G.0R step 3b), the caches and quota of Alt+G (3c).
#[derive(Default)]
pub(crate) struct GitLists {
    mount: String,
    refs: Vec<Value>,
    commits: Vec<Value>,
    caches: Vec<Value>,
    quota: u64,
}

/// The commit picker reads this many commits; the query narrows them in memory.
const PICK: u64 = 1000;

fn short_date(secs: u64) -> String {
    let days = secs / 86_400;
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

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

    /// The rows of the commit picker (Alt+C): `{kind, label, commit, detail}`, branches and tags
    /// whose name holds the typed text, then commits whose message or author holds it or whose
    /// hash starts with it (case aside).
    pub fn git_commit_rows(&self) -> Vec<Value> {
        let Some(Dialog::GitCommits { query, .. }) = &self.dialog else { return Vec::new() };
        let q = query.trim().to_lowercase();
        let hex = q.len() >= 4 && q.bytes().all(|b| b.is_ascii_hexdigit());
        let lists = &self.git_lists;
        let mut rows: Vec<Value> = lists
            .refs
            .iter()
            .filter_map(|r| {
                let name = r["name"].as_str()?;
                let short = short_ref(name);
                (q.is_empty() || short.to_lowercase().contains(&q)).then(|| {
                    let commit = r["commit"].as_str().unwrap_or("");
                    json!({"kind": r["kind"], "label": short, "commit": commit, "detail": &commit[..commit.len().min(12)]})
                })
            })
            .collect();
        rows.extend(lists.commits.iter().filter_map(|c| {
            let (subject, author, commit) = (c["subject"].as_str()?, c["author"].as_str()?, c["commit"].as_str()?);
            let hit = q.is_empty() || subject.to_lowercase().contains(&q) || author.to_lowercase().contains(&q) || (hex && commit.starts_with(&q));
            hit.then(|| {
                let detail = format!("{} · {} · {author}", &commit[..commit.len().min(12)], short_date(c["time"].as_u64().unwrap_or(0)));
                json!({"kind": "commit", "label": subject, "commit": commit, "detail": detail})
            })
        }));
        rows
    }

    /// The rows of Alt+G: the caches, `{mount, url, bytes, mounted}`.
    pub fn git_mount_rows(&self) -> Vec<Value> {
        self.git_lists.caches.clone()
    }

    /// The cache quota in bytes (Alt+G).
    pub fn git_quota(&self) -> u64 {
        self.git_lists.quota
    }

    /// Alt+C: the commit picker of the active panel's mount.
    pub(crate) fn git_commits_dialog(&mut self) {
        let Some(mount) = self.git_mount_of(self.active()) else {
            self.status = Some("Alt+C chooses a commit on a Git panel (Ctrl+G mounts a repository)".into());
            return;
        };
        let refs = self.cmd("git.refs", json!({"mount": mount}));
        let log = self.cmd("git.log", json!({"mount": mount, "limit": PICK}));
        match (refs, log) {
            (Ok(r), Ok(l)) => {
                let mut list: Vec<Value> = r["refs"].as_array().cloned().unwrap_or_default();
                // Branches, then tags, each by name.
                list.sort_by(|a, b| (a["kind"] != "branch", a["name"].as_str()).cmp(&(b["kind"] != "branch", b["name"].as_str())));
                self.git_lists.refs = list;
                self.git_lists.commits = l["commits"].as_array().cloned().unwrap_or_default();
                self.git_lists.mount = mount;
                self.dialog = Some(Dialog::GitCommits { query: String::new(), cursor: 0 });
            }
            (Err(e), _) | (_, Err(e)) => self.status = Some(e.message),
        }
    }

    /// The commit picker's keys (typing goes to its field like any dialog's).
    pub(crate) fn git_commits_keys(&mut self, input: &mut dyn crate::keys::Input) {
        use crate::keys::{Key, Mods};
        const N: Mods = Mods::NONE;
        let n = self.git_commit_rows().len();
        let last = n.saturating_sub(1);
        let Some(Dialog::GitCommits { cursor, .. }) = self.dialog.as_mut() else { return };
        if input.consume(N, Key::Escape) {
            self.dialog = None;
        } else if input.consume(N, Key::Up) {
            *cursor = cursor.saturating_sub(1);
        } else if input.consume(N, Key::Down) {
            *cursor = (*cursor + 1).min(last);
        } else if input.consume(N, Key::PageUp) {
            *cursor = cursor.saturating_sub(10);
        } else if input.consume(N, Key::PageDown) {
            *cursor = (*cursor + 10).min(last);
        } else if input.consume(N, Key::Enter) {
            self.git_commit_open();
        }
    }

    /// Enter in the picker: the panel shows the row's commit.
    pub(crate) fn git_commit_open(&mut self) {
        let Some(Dialog::GitCommits { cursor, .. }) = &self.dialog else { return };
        let rows = self.git_commit_rows();
        let Some(row) = rows.get((*cursor).min(rows.len().saturating_sub(1))) else { return };
        let commit = row["commit"].as_str().unwrap_or("").to_owned();
        let t = crate::state::target(self.active());
        let mount = self.git_lists.mount.clone();
        match self.cmd("git.open", json!({"target": t, "mount": mount, "revision": commit})) {
            Ok(_) => {
                self.dialog = None;
                self.git_sync();
            }
            Err(e) => self.status = Some(e.message),
        }
    }

    /// Keeps the picker's cursor on a row after the text narrowed them.
    pub(crate) fn git_commits_clamp(&mut self) {
        let n = self.git_commit_rows().len();
        if let Some(Dialog::GitCommits { cursor, .. }) = self.dialog.as_mut() {
            *cursor = (*cursor).min(n.saturating_sub(1));
        }
    }

    fn git_lists_reload(&mut self) {
        if let Ok(v) = self.cmd("git.mounts", json!({})) {
            self.git_lists.caches = v["caches"].as_array().cloned().unwrap_or_default();
            self.git_lists.quota = v["quota_bytes"].as_u64().unwrap_or(0);
        }
    }

    /// Alt+G: Git mounts and caches.
    pub(crate) fn git_mounts_dialog(&mut self) {
        self.git_lists_reload();
        self.dialog = Some(Dialog::GitMounts { cursor: 0, confirm: false });
    }

    /// Alt+G's keys: Enter open, P prefetch, U unmount, Del twice remove, arrows, Esc.
    pub(crate) fn git_mounts_keys(&mut self, input: &mut dyn crate::keys::Input) {
        use crate::keys::{Key, Mods};
        const N: Mods = Mods::NONE;
        let Some(Dialog::GitMounts { cursor, confirm }) = self.dialog.clone() else { return };
        let rows = self.git_mount_rows();
        let last = rows.len().saturating_sub(1);
        let row = rows.get(cursor).cloned();
        let mount = row.as_ref().and_then(|r| r["mount"].as_str().map(str::to_owned));
        let set = |fe: &mut Frontend, cursor: usize, confirm: bool| fe.dialog = Some(Dialog::GitMounts { cursor, confirm });
        if input.consume(N, Key::Escape) {
            self.dialog = None;
        } else if input.consume(N, Key::Up) {
            set(self, cursor.saturating_sub(1), false);
        } else if input.consume(N, Key::Down) {
            set(self, (cursor + 1).min(last), false);
        } else if input.consume(N, Key::Delete) {
            let Some(m) = mount else { return };
            if !confirm {
                set(self, cursor, true);
                return;
            }
            let r = self.cmd("git.cache_remove", json!({"mount": m, "confirm": m}));
            match r {
                Ok(_) => self.status = Some(format!("Removed the cache of {}", row.as_ref().and_then(|r| r["url"].as_str()).unwrap_or("?"))),
                Err(e) if e.code == filecraft_model::ErrorCode::Busy => self.status = Some(format!("{} (U unmounts)", e.message)),
                Err(e) => self.status = Some(e.message),
            }
            self.git_lists_reload();
            let n = self.git_mount_rows().len();
            set(self, cursor.min(n.saturating_sub(1)), false);
        } else if input.consume(N, Key::Char('u')) {
            if let Some(m) = mount {
                match self.cmd("git.unmount", json!({"mount": m})) {
                    Ok(_) => self.status = Some("Unmounted; the cache stays".into()),
                    Err(e) => self.status = Some(e.message),
                }
                self.git_lists_reload();
            }
            set(self, cursor, false);
        } else if input.consume(N, Key::Char('p')) {
            let here = self.tab(self.active()).location.clone().filter(|l| matches!(l, Location::Git(_)));
            match here {
                Some(loc) => match self.cmd("git.prefetch", json!({"location": loc.to_json()})) {
                    Ok(v) => self.status = Some(format!("Downloaded {} file(s) of this directory", v["blobs"].as_u64().unwrap_or(0))),
                    Err(e) => self.status = Some(e.message),
                },
                None => self.status = Some("P downloads the directory a Git panel shows; the active panel shows none".into()),
            }
            self.git_lists_reload();
            set(self, cursor, false);
        } else if input.consume(N, Key::Enter) {
            let Some(r) = row else { return };
            let t = crate::state::target(self.active());
            let result = if r["mounted"] == true {
                let m = r["mount"].as_str().unwrap_or("").to_owned();
                self.cmd("git.refs", json!({"mount": m}))
                    .and_then(|refs| self.cmd("git.open", json!({"target": t, "mount": m, "revision": refs["head"].as_str().unwrap_or("HEAD")})))
            } else {
                self.cmd("git.mount", json!({"target": t, "url": r["url"]}))
            };
            match result {
                Ok(_) => {
                    self.dialog = None;
                    self.git_sync();
                }
                Err(e) => self.status = Some(e.message),
            }
        } else if confirm {
            set(self, cursor, false);
        }
        input.discard_text();
    }

    /// Ctrl+G: an empty "Mount Git" dialog.
    pub(crate) fn git_mount_dialog(&mut self) {
        self.git_bookmark_pending = None;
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
