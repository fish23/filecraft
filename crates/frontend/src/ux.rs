//! FC-UX-01 in the shared frontend: the configurable toolbar, the context menu and breadcrumbs.
//! Buttons and menu items are [`Action`]s, so they do exactly what the keys and menus do.

use filecraft_engine::is_parent_row;
use filecraft_model::{EntryKind, Location};
use serde_json::json;

use crate::keys::{Action, Input, Key, MENU, Mods, action_from_id, action_id};
use crate::state::{Dialog, Frontend, is_archive, target};

/// One button the toolbar can show.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolItem {
    pub action: Action,
    pub label: &'static str,
    pub shown: bool,
}

/// One part of a panel's path.
#[derive(Clone, PartialEq, Debug)]
pub struct Crumb {
    pub label: String,
    pub location: Location,
}

impl Frontend {
    /// The toolbar's buttons in order (empty: no toolbar).
    pub fn toolbar(&self) -> &[(Action, &'static str)] {
        &self.toolbar
    }

    pub(crate) fn read_toolbar(&mut self) {
        let ids = self.engine().setting("toolbar").unwrap_or_default();
        self.toolbar = ids.as_array().into_iter().flatten().filter_map(|v| action_from_id(v.as_str()?)).collect();
    }

    pub(crate) fn open_toolbar(&mut self) {
        let mut items: Vec<ToolItem> = self.toolbar.iter().map(|(action, label)| ToolItem { action: *action, label, shown: true }).collect();
        for (action, label) in MENU.iter().flat_map(|(_, items)| items.iter().map(|(l, a)| (*a, l.trim_end_matches('…')))) {
            if !items.iter().any(|i| i.action == action) && !matches!(action, Action::Toolbar | Action::ContextMenu) {
                items.push(ToolItem { action, label, shown: false });
            }
        }
        self.dialog = Some(Dialog::Toolbar { cursor: 0, items });
    }

    pub(crate) fn toolbar_apply(&mut self, items: &[ToolItem]) {
        let ids: Vec<String> = items.iter().filter(|i| i.shown).map(|i| action_id(i.action)).collect();
        self.run("toolbar.configure", json!({"items": ids}));
    }

    pub(crate) fn open_context_menu(&mut self) {
        let Some(entry) = self.cursor_entry() else { return };
        let up = is_parent_row(&entry.name);
        let name = entry.name.display_lossy();
        let file = entry.kind == EntryKind::File;
        let mut items: Vec<(&'static str, Action)> = vec![("Open", Action::Enter)];
        if !up {
            if file {
                items.extend([("View", Action::View), ("Edit", Action::Edit)]);
                if self.engine().can_launch() {
                    items.push(("Open with…", Action::OpenWith));
                }
            }
            items.extend([("Copy…", Action::Copy), ("Move…", Action::Move), ("Rename…", Action::Rename)]);
            items.extend([("Move to trash…", Action::Trash), ("Delete permanently…", Action::Delete)]);
            items.push(("Pack…", Action::Pack));
            if file && is_archive(&entry.name) {
                items.push(("Unpack…", Action::Unpack));
            }
            items.push(("Select / unselect", Action::SelectToggle));
        }
        items.extend([("New directory…", Action::Mkdir), ("Refresh", Action::Refresh)]);
        let title = if up { "..".to_owned() } else { name };
        self.dialog = Some(Dialog::Context { cursor: 0, title, items });
    }

    /// Keys of the toolbar and context dialogs beyond Enter and Escape; `true` when one was used.
    pub(crate) fn ux_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        let used = match self.dialog.as_mut() {
            Some(Dialog::Context { cursor, items, .. }) => {
                let last = items.len().saturating_sub(1);
                if input.consume(N, Key::Up) {
                    *cursor = cursor.checked_sub(1).unwrap_or(last);
                } else if input.consume(N, Key::Down) {
                    *cursor = if *cursor >= last { 0 } else { *cursor + 1 };
                } else if input.consume(N, Key::Home) {
                    *cursor = 0;
                } else if input.consume(N, Key::End) {
                    *cursor = last;
                } else {
                    return false;
                }
                true
            }
            Some(Dialog::Toolbar { cursor, items }) => {
                let last = items.len().saturating_sub(1);
                // Shift first: an unshifted pattern also takes the shifted key.
                if input.consume(Mods::SHIFT, Key::Up) {
                    if *cursor > 0 {
                        items.swap(*cursor, *cursor - 1);
                        *cursor -= 1;
                    }
                } else if input.consume(Mods::SHIFT, Key::Down) {
                    if *cursor < last {
                        items.swap(*cursor, *cursor + 1);
                        *cursor += 1;
                    }
                } else if input.consume(N, Key::Up) {
                    *cursor = cursor.saturating_sub(1);
                } else if input.consume(N, Key::Down) {
                    *cursor = (*cursor + 1).min(last);
                } else if input.consume(N, Key::Home) {
                    *cursor = 0;
                } else if input.consume(N, Key::End) {
                    *cursor = last;
                } else if input.consume(N, Key::Space) {
                    if let Some(i) = items.get_mut(*cursor) {
                        i.shown = !i.shown;
                    }
                } else {
                    return false;
                }
                true
            }
            _ => false,
        };
        if used {
            input.discard_text();
        }
        used
    }

    /// The parts of a panel's location from the root (in a restricted session the virtual root;
    /// going to a part it may not read is refused like any other navigation).
    pub fn crumbs(&self, side: usize) -> Vec<Crumb> {
        let mut out = Vec::new();
        let mut at = self.tab(side).location.clone();
        while let Some(location) = at {
            let shown = self.engine().display_location(&location);
            let label = shown.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/").to_owned();
            // Nothing lies above the (virtual) root.
            at = self.engine().parent_of(&location).filter(|p| *p != location && shown != "/" && out.len() < 63);
            out.push(Crumb { label, location });
        }
        out.reverse();
        out
    }

    /// Goes to the part `index` of a panel's path.
    pub fn go_crumb(&mut self, side: usize, index: usize) {
        let Some(crumb) = self.crumbs(side).into_iter().nth(index) else { return };
        self.focus(side);
        // A restricted or sandbox session speaks virtual paths, the way they are shown.
        let params = if self.engine().access_policy().is_some() || self.engine().sandbox_root().is_some() {
            json!({"target": target(side), "typed": self.engine().display_location(&crumb.location)})
        } else {
            json!({"target": target(side), "location": crumb.location.to_json()})
        };
        self.run("nav.goto", params);
    }
}
