//! Smaller commands of the catalogue: synchronous navigation (FC-PNL-03), mounted places
//! (FC-UX-02), texts for the clipboard, viewers without a window and what only a frontend can do.

use filecraft_model::{ErrorCode, FcError, Location, NoticeLevel, RawPath};
use serde_json::{Map, Value, json};

use super::{Engine, invalid, is_parent_row, notice_json, opt_u64};
use crate::session::{Pending, Side};

/// FC-PNL-03: while on, going somewhere in one panel takes the other one to the same place
/// relative to its own root.
#[derive(Clone, Debug)]
pub struct Sync {
    pub(super) roots: [Location; 2],
    /// The panels show the same relative place now.
    pub matched: bool,
}

/// A UI command the engine checked; the frontend carries it out.
#[derive(Clone, PartialEq, Debug)]
pub struct UiRequest {
    pub command: String,
    pub params: Map<String, Value>,
}

pub struct Viewing {
    location: Location,
    size: Option<u64>,
    offset: u64,
    hex: bool,
}

const MAX_VIEWERS: usize = 16;
const MAX_VIEW: u64 = 64 << 10;

/// The parts of `path` below `root`, `None` when it is not below it.
fn parts_below(root: &RawPath, path: &RawPath) -> Option<Vec<RawPath>> {
    let parts = |p: &RawPath| p.as_bytes().split(|b| *b == b'/').filter(|c| !c.is_empty()).map(<[u8]>::to_vec).collect::<Vec<_>>();
    let (root, path) = (parts(root), parts(path));
    path.strip_prefix(root.as_slice()).map(|rest| rest.iter().map(|c| RawPath::from_bytes(c.clone())).collect())
}

impl Engine {
    /// Whether the panels go together, and whether they show the same relative place.
    pub fn sync_state(&self) -> Option<bool> {
        self.sync.as_ref().map(|s| s.matched)
    }

    /// `panel.sync_set`: what the panels show now becomes the pair of roots.
    pub(super) fn sync_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let on = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| invalid("enabled must be true or false"))?;
        if !on {
            self.sync = None;
            return Ok(json!({"enabled": false}));
        }
        let at = |side: Side| {
            let panel = &self.session.panels[side.index()];
            panel.tabs[panel.active_tab].location.clone().ok_or_else(|| invalid("a panel shows nothing yet"))
        };
        let roots = [at(Side::Left)?, at(Side::Right)?];
        self.sync = Some(Sync { roots, matched: true });
        Ok(json!({"enabled": true}))
    }

    /// `loc` below `from` becomes the same place below `to`.
    fn counterpart(&self, from: &Location, to: &Location, loc: &Location) -> Option<Location> {
        let below = match (from, loc) {
            (Location::Local(r), Location::Local(l)) => parts_below(r, l),
            (Location::Archive { container: a, entry: r }, Location::Archive { container: b, entry: l }) if a == b => parts_below(r, l),
            (Location::Git(a), Location::Git(b)) if a.mount == b.mount && a.commit == b.commit => parts_below(&a.rel, &b.rel),
            _ => None,
        };
        if let Some(parts) = below {
            return parts.iter().try_fold(to.clone(), |at, name| self.vfs.child(&at, name).ok());
        }
        // Into an archive below the root: the archive of the same name on the other side.
        let Location::Archive { container, entry } = loc else { return None };
        Some(Location::Archive { container: Box::new(self.counterpart(from, to, container)?), entry: entry.clone() })
    }

    /// The other panel follows a navigation of panel `side`. It starts its listing directly, so
    /// this never comes back here; a place it does not have leaves it where it is.
    pub(super) fn sync_follow(&mut self, side: Side, tab: usize, loc: &Location) {
        let Some(sync) = &self.sync else { return };
        if self.session.panels[side.index()].active_tab != tab {
            return; // a tab in the background
        }
        let other = if side == Side::Left { Side::Right } else { Side::Left };
        let wanted = self.counterpart(&sync.roots[side.index()], &sync.roots[other.index()], loc);
        let matched = match wanted {
            None => false, // outside of the pair
            Some(target) => {
                let i = self.session.panels[other.index()].active_tab;
                if self.session.panels[other.index()].tabs[i].location.as_ref() == Some(&target) {
                    true
                } else if self.listing.is_some() {
                    let mut pending = Pending::navigation(None, true);
                    pending.follows = true;
                    self.start_listing(other, i, vec![target], pending);
                    true
                } else {
                    match self.vfs.list(&target) {
                        Ok(entries) => {
                            let t = &mut self.session.panels[other.index()].tabs[i];
                            t.push_history(target.clone());
                            t.space = crate::listing::space_of(&target);
                            t.set_listing(target, entries, false);
                            true
                        }
                        Err(e) => {
                            let notice = self.sync_failed(&target, &e);
                            self.queued.push(notice);
                            false
                        }
                    }
                }
            }
        };
        if let Some(s) = self.sync.as_mut() {
            s.matched = matched;
        }
    }

    pub(super) fn sync_failed(&mut self, target: &Location, e: &FcError) -> Value {
        if let Some(s) = self.sync.as_mut() {
            s.matched = false;
        }
        let place = self.display_location(target);
        let why = if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) { "there is no".to_owned() } else { format!("{}:", e.message) };
        notice_json(NoticeLevel::Warning, Some(e.code), format!("the other panel stays: {why} {place}"))
    }

    // --- places (FC-UX-02) ------------------------------------------------------------------

    fn unconfined(&self) -> Result<(), FcError> {
        if self.ctx.access.is_some() || self.in_sandbox() || self.review.is_some() {
            return Err(FcError::new(ErrorCode::PolicyDenied, "the mounted disks lie outside of this session"));
        }
        Ok(())
    }

    /// `nav.mounts`: the mounted disks; a network one is not asked for its space (it may hang).
    pub(super) fn list_places(&self) -> Result<Value, FcError> {
        self.unconfined()?;
        let mounts: Vec<Value> = filecraft_platform::mounts()
            .into_iter()
            .map(|m| {
                let space = if m.remote { None } else { filecraft_platform::fs_space(&m.path).ok() };
                json!({
                    "location": Location::Local(m.path).to_json(),
                    "filesystem": m.filesystem,
                    "source": m.source,
                    "read_only": m.read_only,
                    "free": space.map(|s| s.0),
                    "total": space.map(|s| s.1),
                })
            })
            .collect();
        Ok(json!({"mounts": mounts}))
    }

    /// `nav.mount_open`: like `nav.goto`, for one of `nav.mounts` still mounted.
    pub(super) fn open_place(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        self.unconfined()?;
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        let mounted = matches!(&loc, Location::Local(raw) if filecraft_platform::mounts().iter().any(|m| m.path == *raw));
        if !mounted {
            return Err(FcError::new(ErrorCode::NotFound, "nothing is mounted there"));
        }
        self.navigate(p, loc, None, true)
    }

    // --- selection and texts ----------------------------------------------------------------

    /// `selection.set`: exactly these names; one that is not shown changes nothing.
    pub(super) fn selection_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let names = p
            .get("names")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|v| match v {
                Value::String(s) => Ok(RawPath::from_bytes(s.clone().into_bytes())),
                Value::Object(m) => filecraft_model::raw_field(m, "name"),
                _ => Err(invalid("names: texts, or objects with name_bytes_hex")),
            })
            .collect::<Result<std::collections::BTreeSet<RawPath>, FcError>>()?;
        let tab = self.tab_mut(p)?;
        let shown: std::collections::HashSet<&RawPath> = tab.visible().map(|e| &e.name).collect();
        if let Some(missing) = names.iter().find(|n| is_parent_row(n) || !shown.contains(n)) {
            return Err(FcError::new(ErrorCode::NotFound, format!("{} is not shown here", missing.display_lossy())));
        }
        let n = names.len();
        tab.selection = names;
        Ok(json!({"selected": n}))
    }

    /// The selected entries, else the one under the cursor: names or whole paths as the session
    /// shows them, one per line.
    pub(super) fn copy_text(&mut self, paths: bool, p: &Map<String, Value>) -> Result<Value, FcError> {
        let here = self.current(p)?;
        let tab = self.tab(p)?;
        let mut names: Vec<RawPath> = tab.selected().into_iter().map(|e| e.name).collect();
        if names.is_empty() {
            names = tab.cursor.iter().filter(|c| !is_parent_row(c)).cloned().collect();
        }
        let lines: Vec<String> = if names.is_empty() && paths {
            vec![self.display_location(&here)] // on `..`: the directory itself
        } else if paths {
            names.iter().filter_map(|n| self.vfs.child(&here, n).ok()).map(|l| self.display_location(&l)).collect()
        } else {
            names.iter().map(RawPath::display_lossy).collect()
        };
        if lines.is_empty() {
            return Err(invalid("nothing is selected"));
        }
        let exact = names.iter().all(|n| std::str::from_utf8(n.as_bytes()).is_ok());
        let text = lines.join("\n");
        let mut params = Map::new();
        params.insert("text".into(), json!(text));
        params.insert("exact".into(), json!(exact));
        self.ui_requests.push(UiRequest { command: "clipboard".into(), params });
        Ok(json!({"text": text, "exact": exact}))
    }

    // --- what only the frontend can do ------------------------------------------------------

    pub(super) fn ui_request(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        if id == "panel.resize" && !opt_u64(p, "percent")?.is_some_and(|n| (5..=95).contains(&n)) {
            return Err(invalid("percent must be from 5 to 95"));
        }
        self.ui_requests.push(UiRequest { command: id.to_owned(), params: p.clone() });
        Ok(json!({}))
    }

    /// The frontend takes these right after the command that left them.
    pub fn take_ui_requests(&mut self) -> Vec<UiRequest> {
        std::mem::take(&mut self.ui_requests)
    }

    // --- viewers ----------------------------------------------------------------------------

    pub(super) fn view_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let hex = view_mode(p.get("mode"))?.unwrap_or(false);
        let location = match p.get("location") {
            Some(v) => Location::from_json(v)?,
            None => {
                let name = self.tab(p)?.cursor.clone().filter(|c| !is_parent_row(c)).ok_or_else(|| invalid("no entry under the cursor"))?;
                self.vfs.child(&self.current(p)?, &name)?
            }
        };
        let entry = self.vfs.stat(&location)?;
        if entry.kind == filecraft_model::EntryKind::Dir {
            return Err(invalid("a directory has no text to view"));
        }
        if self.viewers.len() >= MAX_VIEWERS {
            return Err(FcError::new(ErrorCode::LimitExceeded, format!("{MAX_VIEWERS} viewers are open; close one")));
        }
        let id = self.viewers.keys().next_back().map_or(1, |n| n + 1);
        let size = entry.size.known();
        self.viewers.insert(id, Viewing { location, size, offset: 0, hex });
        Ok(json!({"viewer": id, "size": size}))
    }

    fn viewer(&mut self, p: &Map<String, Value>) -> Result<(u64, &mut Viewing), FcError> {
        let id = opt_u64(p, "viewer")?.ok_or_else(|| invalid("viewer required"))?;
        self.viewers.get_mut(&id).map(|v| (id, v)).ok_or_else(|| FcError::new(ErrorCode::NotFound, format!("no viewer {id}")))
    }

    /// The text (or hex rows) from the viewer's position, which moves behind it.
    pub(super) fn view_read(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let length = opt_u64(p, "length")?.unwrap_or(4096);
        if length == 0 || length > MAX_VIEW {
            return Err(invalid(format!("length must be from 1 to {MAX_VIEW}")));
        }
        let vfs = self.vfs.clone();
        let (_, v) = self.viewer(p)?;
        let (mut bytes, _) = vfs.read_at(&v.location, v.offset, length)?;
        // A character cut at the end comes whole with the next read.
        if !v.hex
            && let Err(e) = std::str::from_utf8(&bytes)
            && e.error_len().is_none()
            && e.valid_up_to() > 0
        {
            bytes.truncate(e.valid_up_to());
        }
        let from = v.offset;
        v.offset += bytes.len() as u64;
        let eof = bytes.is_empty() || v.size.is_some_and(|s| v.offset >= s);
        let text = if v.hex { hex_rows(from, &bytes) } else { String::from_utf8_lossy(&bytes).into_owned() };
        Ok(json!({"offset": from, "next": v.offset, "eof": eof, "mode": if v.hex { "hex" } else { "text" }, "text": text}))
    }

    pub(super) fn view_change(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        let offset = opt_u64(p, "offset")?;
        let mode = view_mode(p.get("mode"))?;
        let (number, v) = self.viewer(p)?;
        match id {
            "viewer.goto" => {
                let offset = offset.ok_or_else(|| invalid("offset required"))?;
                if v.size.is_some_and(|s| offset > s) {
                    return Err(invalid("behind the end of the file"));
                }
                v.offset = offset;
            }
            "viewer.mode_set" => v.hex = mode.ok_or_else(|| invalid("mode required"))?,
            _ => {
                self.viewers.remove(&number);
            }
        }
        Ok(json!({}))
    }
}

fn view_mode(v: Option<&Value>) -> Result<Option<bool>, FcError> {
    match v.map(|v| v.as_str()) {
        None => Ok(None),
        Some(Some("text")) => Ok(Some(false)),
        Some(Some("hex")) => Ok(Some(true)),
        Some(_) => Err(invalid("mode must be text or hex")),
    }
}

fn hex_rows(from: u64, bytes: &[u8]) -> String {
    let rows = bytes.chunks(16).enumerate().map(|(i, row)| {
        let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
        let text: String = row.iter().map(|b| if b.is_ascii_graphic() || *b == b' ' { char::from(*b) } else { '.' }).collect();
        format!("{:08x}  {:<47}  {text}", from + 16 * i as u64, hex.join(" "))
    });
    rows.collect::<Vec<_>>().join("\n")
}
