//! Command dispatch: parse → catalog → policy → handler (FC-CMD-01, FC-ARC-02). Every adapter
//! (GUI, CLI, MCP, tests) goes through [`Engine::execute`].

use filecraft_model::{CommandEnvelope, EntryKind, ErrorCode, FcError, Limits, Location, RawPath, ResponseEnvelope, raw_field};
use filecraft_vfs::Vfs;
use serde_json::{Map, Value, json};

use crate::catalog;
use crate::context::Context;
use crate::session::{Session, Side, Tab};
use crate::view::SortKey;

const MAX_PAGE: u64 = 10_000;

pub struct Engine {
    ctx: Context,
    vfs: Vfs,
    session: Session,
    limits: Limits,
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn obj(params: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    params.as_object().unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn side(name: &str) -> Result<Side, FcError> {
    match name {
        "left" => Ok(Side::Left),
        "right" => Ok(Side::Right),
        _ => Err(invalid(format!("unknown panel {name}"))),
    }
}

fn opt_u64(p: &Map<String, Value>, key: &str) -> Result<Option<u64>, FcError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| invalid(format!("{key} must be a non-negative integer"))),
    }
}

fn opt_bool(p: &Map<String, Value>, key: &str) -> Result<Option<bool>, FcError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| invalid(format!("{key} must be a boolean"))),
    }
}

impl Engine {
    pub fn new(mut ctx: Context) -> Engine {
        let vfs = match ctx.read_roots.take() {
            None => Vfs::unrestricted(),
            Some(roots) => Vfs::rooted(roots),
        };
        Engine { ctx, vfs, session: Session::default(), limits: Limits::default() }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// JSON in, JSON out: the wire form used by CLI and MCP.
    pub fn execute_json(&mut self, request: &str) -> String {
        let response = match CommandEnvelope::parse(request, &self.limits) {
            Ok(env) => self.execute(&env),
            Err(e) => ResponseEnvelope::error("", e),
        };
        response.to_json().to_string()
    }

    pub fn execute(&mut self, env: &CommandEnvelope) -> ResponseEnvelope {
        let result = match catalog::find(&env.command) {
            None => Err(FcError::new(ErrorCode::UnknownCommand, format!("unknown command {}", env.command))),
            Some(spec) => self.ctx.check(spec).and_then(|()| self.dispatch(spec.id, obj(&env.params))),
        };
        match result {
            Ok(data) => ResponseEnvelope::ok(&env.request_id, data),
            Err(e) => ResponseEnvelope::error(&env.request_id, e),
        }
    }

    fn dispatch(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        match id {
            "list_commands" => Ok(json!({
                "commands": catalog::catalog().iter().map(|c| c.to_json(self.ctx.available(c))).collect::<Vec<_>>()
            })),
            "session.inspect" => Ok(self.session.to_json()),
            "panel.focus" => {
                let s = side(p.get("panel").and_then(Value::as_str).ok_or_else(|| invalid("panel required"))?)?;
                self.session.active = s;
                Ok(json!({}))
            }
            "panel.swap" => {
                self.session.panels.swap(0, 1);
                Ok(json!({}))
            }
            "tab.open" => self.tab_open(p),
            "tab.close" => self.tab_close(p),
            "tab.activate" => {
                let side = self.target_side(p)?;
                let i = self.tab_index(side, p)?;
                self.session.panels[side.index()].active_tab = i;
                Ok(json!({}))
            }
            "nav.goto" => {
                let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
                self.navigate(p, loc, None, true)
            }
            "nav.enter" => self.enter(p),
            "nav.parent" => self.parent(p),
            "nav.back" => self.history_step(p, -1),
            "nav.forward" => self.history_step(p, 1),
            "nav.refresh" => self.refresh(p),
            "nav.list" => self.list(p),
            "cursor.set" => {
                let name = self.existing_name(p)?;
                self.tab_mut(p)?.cursor = Some(name);
                Ok(json!({}))
            }
            "cursor.move" => self.cursor_move(p),
            "selection.toggle" => {
                let name = self.existing_name(p)?;
                let tab = self.tab_mut(p)?;
                if !tab.selection.remove(&name) {
                    tab.selection.insert(name);
                }
                Ok(json!({}))
            }
            "selection.all" | "selection.invert" | "selection.clear" => {
                let tab = self.tab_mut(p)?;
                let visible: Vec<RawPath> = tab.view().into_iter().map(|e| e.name).collect();
                match id {
                    "selection.all" => tab.selection = visible.into_iter().collect(),
                    "selection.clear" => tab.selection.clear(),
                    _ => tab.selection = visible.into_iter().filter(|n| !tab.selection.contains(n)).collect(),
                }
                Ok(json!({}))
            }
            "view.sort_set" => {
                let key = p.get("key").and_then(Value::as_str).ok_or_else(|| invalid("key required"))?;
                let key = SortKey::parse(key).ok_or_else(|| invalid(format!("unknown sort key {key}")))?;
                let descending = opt_bool(p, "descending")?.unwrap_or(false);
                let dirs_first = opt_bool(p, "dirs_first")?;
                let tab = self.tab_mut(p)?;
                tab.sort.key = key;
                tab.sort.descending = descending;
                if let Some(d) = dirs_first {
                    tab.sort.dirs_first = d;
                }
                Ok(json!({}))
            }
            "view.hidden_set" => {
                let show = opt_bool(p, "show")?.ok_or_else(|| invalid("show required"))?;
                self.tab_mut(p)?.show_hidden = show;
                Ok(json!({}))
            }
            other => Err(FcError::new(ErrorCode::Unimplemented, format!("{other} has no handler"))),
        }
    }

    // --- targets ---------------------------------------------------------------------------

    fn target_side(&self, p: &Map<String, Value>) -> Result<Side, FcError> {
        match p.get("target") {
            None => Ok(self.session.active),
            Some(Value::Object(t)) => match t.get("panel").and_then(Value::as_str) {
                None | Some("active") => Ok(self.session.active),
                Some(s) => side(s),
            },
            Some(_) => Err(invalid("target must be an object")),
        }
    }

    fn tab_index(&self, side: Side, p: &Map<String, Value>) -> Result<usize, FcError> {
        let panel = &self.session.panels[side.index()];
        let i = opt_u64(p, "index")?.ok_or_else(|| invalid("index required"))?;
        usize::try_from(i).ok().filter(|&i| i < panel.tabs.len()).ok_or_else(|| invalid("no such tab"))
    }

    /// The target tab: `target.tab` if given, else the panel's active tab.
    fn target_tab(&self, p: &Map<String, Value>) -> Result<(Side, usize), FcError> {
        let side = self.target_side(p)?;
        let panel = &self.session.panels[side.index()];
        let tab = match p.get("target").and_then(|t| t.get("tab")) {
            None => panel.active_tab,
            Some(v) => {
                let i = v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| invalid("target.tab"))?;
                if i >= panel.tabs.len() {
                    return Err(invalid("no such tab"));
                }
                i
            }
        };
        Ok((side, tab))
    }

    fn tab(&self, p: &Map<String, Value>) -> Result<&Tab, FcError> {
        let (s, i) = self.target_tab(p)?;
        Ok(&self.session.panels[s.index()].tabs[i])
    }

    fn tab_mut(&mut self, p: &Map<String, Value>) -> Result<&mut Tab, FcError> {
        let (s, i) = self.target_tab(p)?;
        Ok(&mut self.session.panels[s.index()].tabs[i])
    }

    /// `name`/`name_bytes_hex` of an entry in the current listing.
    fn existing_name(&self, p: &Map<String, Value>) -> Result<RawPath, FcError> {
        let name = raw_field(p, "name")?;
        if self.tab(p)?.entries.iter().any(|e| e.name == name) {
            Ok(name)
        } else {
            Err(FcError::new(ErrorCode::NotFound, "no such entry in the current listing"))
        }
    }

    // --- navigation ------------------------------------------------------------------------

    /// Lists `loc` first; only a successful listing changes the tab (FC-PNL-01).
    fn navigate(&mut self, p: &Map<String, Value>, loc: Location, cursor: Option<RawPath>, record: bool) -> Result<Value, FcError> {
        let entries = self.vfs.list(&loc)?;
        let tab = self.tab_mut(p)?;
        if record {
            tab.push_history(loc.clone());
        }
        tab.set_listing(loc, entries, false);
        tab.cursor = cursor.filter(|c| tab.entries.iter().any(|e| &e.name == c));
        Ok(json!({"generation": tab.generation}))
    }

    fn current(&self, p: &Map<String, Value>) -> Result<Location, FcError> {
        self.tab(p)?.location.clone().ok_or_else(|| invalid("the tab has no location yet"))
    }

    fn enter(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        let name = tab.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
        let entry = tab.entries.iter().find(|e| e.name == name).ok_or_else(|| invalid("cursor entry vanished"))?;
        match entry.kind {
            EntryKind::Dir | EntryKind::Symlink => {
                let loc = self.vfs.child(&self.current(p)?, &name)?;
                self.navigate(p, loc, None, true)
            }
            _ => Err(FcError::new(ErrorCode::Unimplemented, "opening files (Smart Open) arrives in FC.07")),
        }
    }

    fn parent(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let cur = self.current(p)?;
        let (parent, name) = self.vfs.parent(&cur).ok_or_else(|| invalid("already at the top"))?;
        self.navigate(p, parent, Some(name), true)
    }

    fn history_step(&mut self, p: &Map<String, Value>, delta: isize) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        let target = tab.history_index.checked_add_signed(delta).filter(|&i| i < tab.history.len());
        let target = target.ok_or_else(|| invalid("no history in that direction"))?;
        let loc = tab.history[target].clone();
        self.navigate(p, loc, None, false)?;
        let tab = self.tab_mut(p)?;
        tab.history_index = target;
        Ok(json!({"generation": tab.generation}))
    }

    fn refresh(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let loc = self.current(p)?;
        let entries = self.vfs.list(&loc)?;
        let tab = self.tab_mut(p)?;
        tab.set_listing(loc, entries, true);
        Ok(json!({"generation": tab.generation}))
    }

    fn list(&self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let tab = self.tab(p)?;
        if tab.location.is_none() {
            return Err(invalid("the tab has no location yet"));
        }
        let offset = opt_u64(p, "offset")?.unwrap_or(0);
        let limit = opt_u64(p, "limit")?.unwrap_or(1000);
        if limit > MAX_PAGE {
            return Err(invalid(format!("limit must be at most {MAX_PAGE}")));
        }
        let view = tab.view();
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(view.len());
        let end = start.saturating_add(usize::try_from(limit).unwrap_or(usize::MAX)).min(view.len());
        Ok(json!({
            "generation": tab.generation,
            "total": view.len(),
            "offset": start,
            "entries": view[start..end].iter().map(|e| e.to_json()).collect::<Vec<_>>(),
        }))
    }

    fn cursor_move(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let to = p.get("to").and_then(Value::as_str);
        let by = match p.get("by") {
            None => None,
            Some(v) => Some(v.as_i64().ok_or_else(|| invalid("by must be an integer"))?),
        };
        let tab = self.tab_mut(p)?;
        let view = tab.view();
        if view.is_empty() {
            tab.cursor = None;
            return Ok(json!({}));
        }
        let last = view.len() - 1;
        let current = tab.cursor.as_ref().and_then(|c| view.iter().position(|e| &e.name == c));
        let index = match (to, by) {
            (Some("first"), None) => 0,
            (Some("last"), None) => last,
            (None, Some(d)) => match current {
                None => 0,
                Some(i) => {
                    let i = i64::try_from(i).unwrap_or(i64::MAX).saturating_add(d);
                    usize::try_from(i.max(0)).unwrap_or(0).min(last)
                }
            },
            _ => return Err(invalid("give either to=first|last or by=<n>")),
        };
        tab.cursor = Some(view[index].name.clone());
        Ok(json!({}))
    }

    fn tab_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let side = self.target_side(p)?;
        let loc = match p.get("location") {
            Some(v) => Location::from_json(v)?,
            None => self.current(p)?,
        };
        let entries = self.vfs.list(&loc)?;
        let mut tab = Tab::default();
        tab.push_history(loc.clone());
        tab.set_listing(loc, entries, false);
        let panel = &mut self.session.panels[side.index()];
        panel.tabs.push(tab);
        panel.active_tab = panel.tabs.len() - 1;
        Ok(json!({"index": panel.active_tab}))
    }

    fn tab_close(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let side = self.target_side(p)?;
        let i = self.tab_index(side, p)?;
        let panel = &mut self.session.panels[side.index()];
        if panel.tabs.len() == 1 {
            return Err(invalid("a panel keeps at least one tab"));
        }
        panel.tabs.remove(i);
        if panel.active_tab >= panel.tabs.len() || panel.active_tab > i {
            panel.active_tab = panel.active_tab.saturating_sub(1).min(panel.tabs.len() - 1);
        }
        Ok(json!({}))
    }
}
