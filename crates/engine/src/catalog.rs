//! The single command catalog (FC-CMD-01) for GUI, keymap, CLI and MCP. A command without an
//! implementation is listed but answers `unimplemented`; it never pretends success.

use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// Engine-owned session state (panels, tabs, cursor, selection, view settings).
    Session,
    /// Reads filesystem data (within read roots for automation).
    Read,
    /// Changes filesystem data (within write roots for automation).
    Write,
    /// Starts external programs: default deny for CLI/MCP (FC-OPEN-05).
    Launch,
    /// Presentation-only; `unsupported_context` without a UI.
    Ui,
    /// Persistent configuration (settings, themes, keymap, associations, bookmarks).
    Config,
    /// Sandbox owner actions: never for sandbox agents or automation (§5a.4).
    Owner,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Session => "session",
            Scope::Read => "read",
            Scope::Write => "write",
            Scope::Launch => "launch",
            Scope::Ui => "ui",
            Scope::Config => "config",
            Scope::Owner => "owner",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub id: &'static str,
    pub scope: Scope,
    pub ui_only: bool,
    pub implemented: bool,
}

impl CommandSpec {
    pub fn to_json(&self, available: bool) -> Value {
        json!({
            "id": self.id,
            "scope": self.scope.as_str(),
            "ui_only": self.ui_only,
            "implemented": self.implemented,
            "available": available,
        })
    }
}

const fn c(id: &'static str, scope: Scope, implemented: bool) -> CommandSpec {
    CommandSpec { id, scope, ui_only: matches!(scope, Scope::Ui), implemented }
}

use Scope::{Config, Launch, Owner, Read, Session, Ui, Write};

const CATALOG: &[CommandSpec] = &[
    c("list_commands", Session, true),
    c("session.inspect", Session, true),
    c("session.save", Session, false),
    c("session.restore", Session, false),
    // panels and tabs
    c("panel.focus", Session, true),
    c("panel.swap", Session, true),
    c("panel.sync_set", Session, false),
    c("panel.resize", Ui, false),
    c("panel.reset_split", Ui, false),
    c("panel.maximize", Ui, false),
    c("panel.restore", Ui, false),
    c("tab.open", Read, true),
    c("tab.close", Session, true),
    c("tab.activate", Session, true),
    c("tab.reorder", Session, false),
    // navigation
    c("nav.goto", Read, true),
    c("nav.enter", Read, true),
    c("nav.parent", Read, true),
    c("nav.back", Read, true),
    c("nav.forward", Read, true),
    c("nav.refresh", Read, true),
    c("nav.list", Session, true),
    c("nav.mounts", Read, false),
    c("nav.mount_open", Read, false),
    // selection, cursor, view
    c("selection.set", Session, false),
    c("selection.toggle", Session, true),
    c("selection.all", Session, true),
    c("selection.clear", Session, true),
    c("selection.invert", Session, true),
    c("selection.mask", Session, false),
    c("cursor.move", Session, true),
    c("cursor.set", Session, true),
    c("view.mode_set", Session, false),
    c("view.sort_set", Session, true),
    c("view.filter_set", Session, false),
    c("view.hidden_set", Session, true),
    c("view.columns_set", Session, false),
    c("view.density_set", Session, false),
    c("view.colors_set", Session, false),
    c("view.quick_search", Session, false),
    // file operations
    c("file.copy", Write, true),
    c("file.move", Write, true),
    c("file.rename", Write, true),
    c("file.mkdir", Write, true),
    c("file.trash", Write, false),
    c("file.delete", Write, false),
    c("operation.list", Read, true),
    c("operation.status", Read, true),
    c("operation.cancel", Session, true),
    c("operation.pause", Session, true),
    c("operation.resume", Session, true),
    c("operation.set_mode", Session, true),
    c("operation.reorder", Session, true),
    c("operation.resolve_collision", Write, true),
    c("operation.recover", Write, false),
    c("archive.pack", Write, false),
    c("archive.unpack", Write, false),
    c("rename.preview", Read, false),
    c("rename.apply", Write, false),
    // content API (FC-FILE)
    c("file.read", Read, false),
    c("file.write", Write, false),
    c("file.write_begin", Write, false),
    c("file.write_chunk", Write, false),
    c("file.write_commit", Write, false),
    c("file.write_abort", Write, false),
    c("file.stat", Read, false),
    c("file.find", Read, false),
    // open, view, edit
    c("file.open", Launch, false),
    c("file.open_with", Launch, false),
    c("file.execute", Launch, false),
    c("file.edit", Launch, false),
    c("file.view", Read, false),
    c("viewer.read", Read, false),
    c("viewer.close", Session, false),
    c("viewer.mode_set", Session, false),
    c("viewer.goto", Session, false),
    // configuration
    c("bookmark.list", Config, false),
    c("bookmark.add", Config, false),
    c("bookmark.edit", Config, false),
    c("bookmark.remove", Config, false),
    c("bookmark.open", Read, false),
    c("association.list", Config, false),
    c("association.set", Config, false),
    c("association.remove", Config, false),
    c("association.reset", Config, false),
    c("theme.list", Config, false),
    c("theme.apply", Config, false),
    c("theme.preview", Ui, false),
    c("theme.clone", Config, false),
    c("theme.import", Config, false),
    c("theme.export", Config, false),
    c("theme.reset", Config, false),
    c("settings.get", Config, false),
    c("settings.set", Config, false),
    c("settings.reset", Config, false),
    c("keymap.list", Config, false),
    c("keymap.bind", Config, false),
    c("keymap.unbind", Config, false),
    c("keymap.reset", Config, false),
    // UI
    c("clipboard.copy_name", Ui, false),
    c("clipboard.copy_path", Ui, false),
    c("toolbar.configure", Ui, false),
    c("ui.dialog_open", Ui, false),
    c("ui.dialog_close", Ui, false),
    // SandboxFS (§5a.7)
    c("sandbox.create", Owner, false),
    c("sandbox.open", Owner, false),
    c("sandbox.close", Session, false),
    c("sandbox.list", Owner, false),
    c("sandbox.inspect", Read, false),
    c("sandbox.diff", Read, false),
    c("sandbox.journal", Read, false),
    c("sandbox.validate", Owner, false),
    c("sandbox.commit", Owner, false),
    c("sandbox.discard", Owner, false),
    c("review.open", Ui, false),
    c("review.close", Ui, false),
    c("review.filter_set", Ui, false),
];

pub fn catalog() -> &'static [CommandSpec] {
    CATALOG
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    CATALOG.iter().find(|c| c.id == id)
}
