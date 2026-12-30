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

/// The type of one parameter (review P3, FC-QA-01).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParamType {
    /// A location object (`{"kind": "local", …}`); virtual in a restricted session.
    Location,
    /// An array of location objects.
    Locations,
    /// `{"panel": "left"|"right"|"active", "tab": n}`, both optional.
    Target,
    /// A single entry name: `<name>` (text) or `<name>_bytes_hex` (raw bytes), exactly one.
    Name,
    Str,
    Bool,
    /// A non-negative integer.
    UInt,
    Int,
    Object,
    Array,
    /// Any JSON value (a setting's value).
    Any,
}

impl ParamType {
    pub fn as_str(self) -> &'static str {
        match self {
            ParamType::Location => "location",
            ParamType::Locations => "locations",
            ParamType::Target => "target",
            ParamType::Name => "name",
            ParamType::Str => "string",
            ParamType::Bool => "bool",
            ParamType::UInt => "uint",
            ParamType::Int => "int",
            ParamType::Object => "object",
            ParamType::Array => "array",
            ParamType::Any => "any",
        }
    }
}

/// One declared parameter of a command.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub ty: ParamType,
    pub required: bool,
    /// Only for a human user: refused for automation (e.g. FC-FS-09 `direct`).
    pub human_only: bool,
}

const fn opt(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, required: false, human_only: false }
}

const fn req(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, required: true, human_only: false }
}

const fn human(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, required: false, human_only: true }
}

#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub id: &'static str,
    pub scope: Scope,
    pub ui_only: bool,
    pub implemented: bool,
    /// The declared parameters; every implemented command has them (an empty list: none).
    pub params: Option<&'static [Param]>,
}

impl CommandSpec {
    pub fn to_json(&self, available: bool) -> Value {
        let mut v = json!({
            "id": self.id,
            "scope": self.scope.as_str(),
            "ui_only": self.ui_only,
            "implemented": self.implemented,
            "available": available,
        });
        if let Some(params) = self.params {
            v["params"] =
                params.iter().map(|p| json!({"name": p.name, "type": p.ty.as_str(), "required": p.required, "human_only": p.human_only})).collect();
        }
        v
    }

    const fn with(self, params: &'static [Param]) -> CommandSpec {
        CommandSpec { params: Some(params), ..self }
    }
}

const fn c(id: &'static str, scope: Scope, implemented: bool) -> CommandSpec {
    CommandSpec { id, scope, ui_only: matches!(scope, Scope::Ui), implemented, params: None }
}

use ParamType::{Any, Array, Int, Locations, Name, Object, Str, Target, UInt};
use ParamType::{Bool as B, Location as L};

const T: Param = opt("target", Target);
const NONE: &[Param] = &[];
const TARGET: &[Param] = &[T];
const OP_ID: &[Param] = &[req("id", UInt)];
const TRANSFER: &[Param] =
    &[T, opt("sources", Locations), opt("dest", L), opt("on_collision", Str), opt("mode", Str), opt("start", Str), human("direct", B)];

use Scope::{Config, Launch, Owner, Read, Session, Ui, Write};

const CATALOG: &[CommandSpec] = &[
    c("list_commands", Session, true).with(NONE),
    c("session.inspect", Session, true).with(NONE),
    c("session.save", Session, true).with(NONE),
    c("session.restore", Session, true).with(NONE),
    // panels and tabs
    c("panel.focus", Session, true).with(&[req("panel", Str)]),
    c("panel.swap", Session, true).with(NONE),
    c("panel.sync_set", Session, true).with(&[req("enabled", B)]),
    // The left panel's share in per cent.
    c("panel.resize", Ui, true).with(&[req("percent", UInt)]),
    c("panel.reset_split", Ui, true).with(NONE),
    c("panel.maximize", Ui, true).with(TARGET),
    c("panel.restore", Ui, true).with(NONE),
    c("tab.open", Read, true).with(&[T, opt("location", L)]),
    c("tab.close", Session, true).with(&[T, req("index", UInt)]),
    c("tab.activate", Session, true).with(&[T, req("index", UInt)]),
    c("tab.reorder", Session, true).with(&[T, req("index", UInt), req("to", UInt)]),
    // navigation
    c("nav.goto", Read, true).with(&[T, req("location", L), opt("cursor", Name)]),
    c("nav.enter", Read, true).with(&[T, opt("into", Target)]),
    c("nav.parent", Read, true).with(TARGET),
    c("nav.back", Read, true).with(TARGET),
    c("nav.forward", Read, true).with(TARGET),
    c("nav.refresh", Read, true).with(TARGET),
    c("nav.list", Session, true).with(&[T, opt("offset", UInt), opt("limit", UInt)]),
    c("nav.mounts", Read, true).with(NONE),
    c("nav.mount_open", Read, true).with(&[T, req("location", L)]),
    // selection, cursor, view
    c("selection.set", Session, true).with(&[T, req("names", Array)]),
    c("selection.toggle", Session, true).with(&[T, req("name", Name)]),
    c("selection.all", Session, true).with(TARGET),
    c("selection.clear", Session, true).with(TARGET),
    c("selection.invert", Session, true).with(TARGET),
    // D-43: select or unselect by masks (`*.txt;abc.*`), files only unless `dirs`.
    c("selection.mask", Session, true).with(&[T, req("mask", Str), req("select", B), opt("dirs", B)]),
    c("cursor.move", Session, true).with(&[T, opt("to", Str), opt("by", Int)]),
    c("cursor.set", Session, true).with(&[T, req("name", Name)]),
    c("tree.children", Read, true).with(&[req("location", L), opt("hidden", B), opt("limit", UInt)]),
    c("view.mode_set", Session, true).with(&[T, req("mode", Str)]),
    c("view.sort_set", Session, true).with(&[T, req("key", Str), opt("descending", B), opt("dirs_first", B)]),
    c("view.filter_set", Session, true).with(&[T, opt("mask", Str), opt("extensions", Any), opt("kind", Str)]),
    c("view.hidden_set", Session, true).with(&[T, req("show", B)]),
    c("view.columns_set", Session, true).with(&[T, opt("columns", Any)]),
    c("view.density_set", Config, true).with(&[opt("row_height", UInt), opt("icon_size", UInt), opt("thumbnail_size", UInt)]),
    c("view.colors_set", Config, true).with(&[opt("enabled", B), opt("rules", Any)]),
    c("view.quick_search", Ui, true).with(&[opt("text", Str)]),
    // file operations
    c("file.copy", Write, true).with(TRANSFER),
    c("file.move", Write, true).with(TRANSFER),
    c("file.rename", Write, true).with(&[T, opt("source", L), req("new_name", Name)]),
    c("file.mkdir", Write, true).with(&[T, opt("parent", L), req("name", Name)]),
    c("file.trash", Write, true).with(&[T, opt("sources", Locations), opt("mode", Str)]),
    c("file.delete", Write, true).with(&[T, opt("sources", Locations), opt("mode", Str), opt("confirm", B)]),
    c("operation.list", Read, true).with(NONE),
    c("operation.status", Read, true).with(OP_ID),
    c("operation.cancel", Session, true).with(OP_ID),
    c("operation.pause", Session, true).with(OP_ID),
    c("operation.resume", Session, true).with(OP_ID),
    c("operation.set_mode", Session, true).with(&[req("id", UInt), req("mode", Str)]),
    c("operation.reorder", Session, true).with(&[req("id", UInt), req("index", UInt)]),
    c("operation.resolve_collision", Write, true).with(&[req("id", UInt), req("request_id", UInt), req("option", Str), opt("apply_to_rest", B)]),
    c("operation.recover", Write, true).with(&[opt("sandbox", Str)]),
    c("archive.pack", Write, true).with(&[T, opt("sources", Locations), opt("dest", L), req("name", Name), opt("format", Str)]),
    c("archive.unpack", Write, true).with(&[T, opt("source", L), opt("dest", L), opt("subdir", B), opt("on_collision", Str)]),
    c("rename.preview", Read, true).with(&[T, opt("names", Array), opt("spec", Object)]),
    c("rename.apply", Write, true).with(&[opt("token", Str), opt("undo", B)]),
    // content API (FC-FILE)
    c("file.read", Read, true).with(&[req("location", L), opt("offset", UInt), opt("length", UInt)]),
    c("file.write", Write, true).with(&[req("location", L), opt("mode", Str), opt("expected", Object), opt("text", Str), opt("bytes_hex", Str)]),
    c("file.write_begin", Write, true).with(&[req("location", L), opt("mode", Str), opt("expected", Object)]),
    c("file.write_chunk", Write, true).with(&[req("handle", Str), opt("offset", UInt), opt("text", Str), opt("bytes_hex", Str)]),
    c("file.write_commit", Write, true).with(&[req("handle", Str)]),
    c("file.write_abort", Write, true).with(&[req("handle", Str)]),
    c("file.stat", Read, true).with(&[req("location", L)]),
    c("file.find", Read, true).with(&[
        T,
        opt("root", L),
        opt("mask", Str),
        opt("include_archives", B),
        opt("limit", UInt),
        opt("max_depth", UInt),
        opt("max_seconds", UInt),
    ]),
    // open, view, edit
    c("file.open", Launch, true).with(&[T, opt("location", L), opt("confirmed", B), opt("terminal", B)]),
    c("file.open_with", Launch, true).with(&[T, opt("location", L), req("argv", Array), opt("always", B), opt("terminal", B)]),
    c("file.execute", Launch, true).with(&[T, opt("location", L), opt("args", Array), opt("confirmed", B), opt("terminal", B)]),
    c("file.edit", Launch, true).with(&[T, opt("location", L), opt("terminal", B)]),
    c("terminal.open", Launch, true).with(&[T]),
    c("shell.open", Launch, true).with(&[T, opt("terminal", B)]),
    // A viewer without a window: a file, a position and a mode (the F3 window has its own).
    c("file.view", Read, true).with(&[T, opt("location", L), opt("mode", Str)]),
    c("viewer.read", Read, true).with(&[req("viewer", UInt), opt("length", UInt)]),
    c("viewer.close", Session, true).with(&[req("viewer", UInt)]),
    c("viewer.mode_set", Session, true).with(&[req("viewer", UInt), req("mode", Str)]),
    c("viewer.goto", Session, true).with(&[req("viewer", UInt), req("offset", UInt)]),
    // configuration
    c("bookmark.list", Config, true).with(NONE),
    c("bookmark.add", Config, true).with(&[T, req("label", Str), opt("location", L), opt("git", Object), opt("drive", Str)]),
    // D-44: `drive` = "C".."Z" or null (no drive).
    c("bookmark.edit", Config, true).with(&[req("id", Str), opt("label", Str), opt("location", L), opt("drive", Any)]),
    c("bookmark.remove", Config, true).with(&[req("id", Str)]),
    c("bookmark.open", Read, true).with(&[T, req("id", Str), opt("ca_file", Str)]),
    c("association.list", Config, true).with(NONE),
    c("association.set", Config, true).with(&[req("match", Str), req("argv", Array)]),
    c("association.remove", Config, true).with(&[req("match", Str)]),
    c("association.reset", Config, true).with(NONE),
    c("theme.list", Config, true).with(NONE),
    c("theme.get", Config, true).with(&[opt("id", Str)]),
    c("theme.apply", Config, true).with(&[req("id", Str)]),
    c("theme.preview", Ui, true).with(&[opt("id", Str)]),
    c("theme.clone", Config, true).with(&[req("id", Str), opt("new_id", Str), opt("name", Str)]),
    c("theme.set_token", Config, true).with(&[req("id", Str), req("mode", Str), req("token", Str), req("value", Any)]),
    c("theme.import", Config, true).with(&[opt("data", Str), opt("location", L), opt("id", Str)]),
    c("theme.export", Config, true).with(&[req("id", Str), opt("location", L)]),
    c("theme.reset", Config, true).with(&[opt("id", Str)]),
    c("settings.get", Config, true).with(&[opt("key", Str)]),
    c("settings.set", Config, true).with(&[req("key", Str), req("value", Any)]),
    c("settings.reset", Config, true).with(&[opt("key", Str)]),
    c("keymap.list", Config, true).with(NONE),
    c("keymap.bind", Config, true).with(&[opt("context", Str), req("keys", Str), req("action", Str), opt("replace", B)]),
    c("keymap.unbind", Config, true).with(&[opt("context", Str), req("keys", Str)]),
    c("keymap.reset", Config, true).with(&[opt("context", Str)]),
    // UI
    c("clipboard.copy_name", Ui, true).with(TARGET),
    c("clipboard.copy_path", Ui, true).with(TARGET),
    c("toolbar.configure", Ui, true).with(&[req("items", Array)]),
    c("ui.dialog_open", Ui, true).with(&[req("dialog", Str)]),
    c("ui.dialog_close", Ui, true).with(NONE),
    // SandboxFS (§5a.7)
    // Git mounts (SPEC §17.4, D-37): reaching the network or changing the cache is the owner's.
    // D-46: `fetch: false` opens an existing cache without connecting; `path` = directory shown.
    c("git.mount", Owner, true).with(&[T, req("url", Str), opt("revision", Str), opt("ca_file", Str), opt("fetch", B), opt("path", Str)]),
    c("git.open", Read, true).with(&[T, req("mount", Str), req("revision", Str)]),
    c("git.refs", Read, true).with(&[req("mount", Str)]),
    c("git.log", Read, true).with(&[req("mount", Str), opt("query", Str), opt("limit", UInt)]),
    c("git.fetch", Owner, true).with(&[req("mount", Str)]),
    c("git.prefetch", Owner, true).with(&[req("location", L)]),
    c("git.mounts", Read, true).with(NONE),
    // Local web server (D-55): opening a listener is the owner's.
    c("serve.start", Owner, true).with(&[T, opt("share", B), opt("live", B), opt("port", UInt), opt("new_key", B), opt("confirm", B)]),
    c("serve.stop", Owner, true).with(NONE),
    c("serve.status", Owner, true).with(&[T]),
    c("git.unmount", Owner, true).with(&[req("mount", Str)]),
    c("git.cache_remove", Owner, true).with(&[req("mount", Str), req("confirm", Str)]),
    c("sandbox.create", Owner, true).with(&[req("base", L), opt("quota", UInt), opt("label", Str)]),
    // D-52: only to look at; a writer is started with `--sandbox-open`.
    c("sandbox.open", Owner, true).with(&[req("id", Str), opt("mode", Str)]),
    c("sandbox.close", Owner, true).with(&[req("id", Str)]),
    c("sandbox.list", Owner, true).with(NONE),
    c("sandbox.inspect", Read, true).with(&[opt("id", Str)]),
    c("sandbox.diff", Read, true).with(&[opt("id", Str), opt("filter", Str), opt("offset", UInt), opt("limit", UInt)]),
    c("sandbox.journal", Read, true).with(&[opt("id", Str), opt("offset", UInt), opt("limit", UInt)]),
    c("sandbox.validate", Owner, true).with(&[req("id", Str)]),
    c("sandbox.commit", Owner, true).with(&[req("id", Str), req("generation", UInt), req("confirm", Str)]),
    c("sandbox.discard", Owner, true).with(&[req("id", Str), req("confirm", Str)]),
    c("sandbox.remove", Owner, true).with(&[req("id", Str), req("confirm", Str)]),
    c("review.open", Ui, true).with(&[req("id", Str)]),
    c("review.close", Ui, true).with(NONE),
    c("review.filter_set", Ui, true).with(&[req("filter", Str)]),
];

pub fn catalog() -> &'static [CommandSpec] {
    CATALOG
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    CATALOG.iter().find(|c| c.id == id)
}

fn invalid(msg: impl Into<String>) -> filecraft_model::FcError {
    filecraft_model::FcError::new(filecraft_model::ErrorCode::InvalidParams, msg)
}

/// The declared parameter a request key belongs to (`<name>_bytes_hex` for a [`ParamType::Name`]).
fn declared<'a>(params: &'a [Param], key: &str) -> Option<&'a Param> {
    params.iter().find(|p| p.name == key || (p.ty == ParamType::Name && key.strip_suffix("_bytes_hex") == Some(p.name)))
}

fn type_ok(ty: ParamType, v: &Value) -> bool {
    match ty {
        ParamType::Location => v.get("kind").is_some_and(Value::is_string),
        ParamType::Locations => v.as_array().is_some_and(|a| a.iter().all(|x| x.get("kind").is_some_and(Value::is_string))),
        ParamType::Target => v.as_object().is_some_and(|o| {
            o.iter().all(|(k, x)| match k.as_str() {
                "panel" => x.is_string(),
                "tab" => x.is_u64(),
                _ => false,
            })
        }),
        ParamType::Name | ParamType::Str => v.is_string(),
        ParamType::Bool => v.is_boolean(),
        ParamType::UInt => v.is_u64(),
        ParamType::Int => v.is_i64() || v.is_u64(),
        ParamType::Object => v.is_object(),
        ParamType::Array => v.is_array(),
        ParamType::Any => true,
    }
}

/// Checks a request's parameters against the command's schema before any handler runs, the same
/// for every frontend (review P3, B10): unknown or misspelt parameters, missing required ones and
/// wrong types are `invalid_params`; a human-only parameter from automation is `policy_denied`.
pub fn validate(spec: &CommandSpec, params: &serde_json::Map<String, Value>, automation: bool) -> Result<(), filecraft_model::FcError> {
    let Some(declared_params) = spec.params else { return Ok(()) };
    for (key, v) in params {
        let Some(p) = declared(declared_params, key) else {
            let accepted: Vec<&str> = declared_params.iter().map(|p| p.name).collect();
            let accepted = if accepted.is_empty() { "none".to_owned() } else { accepted.join(", ") };
            return Err(invalid(format!("unknown parameter `{key}` for {} (accepted: {accepted})", spec.id)));
        };
        let ty = if key == p.name { p.ty } else { ParamType::Str };
        if !type_ok(ty, v) {
            return Err(invalid(format!("parameter `{key}` of {} must be of type {}", spec.id, p.ty.as_str())));
        }
        if p.human_only && automation && v != &Value::Bool(false) {
            return Err(filecraft_model::FcError::new(
                filecraft_model::ErrorCode::PolicyDenied,
                format!("parameter `{key}` of {} is for a human user only", spec.id),
            ));
        }
    }
    for p in declared_params {
        let hex = format!("{}_bytes_hex", p.name);
        let given = params.contains_key(p.name) as u8 + (p.ty == ParamType::Name && params.contains_key(&hex)) as u8;
        if given > 1 {
            return Err(invalid(format!("give `{}` or `{hex}`, not both", p.name)));
        }
        if p.required && given == 0 {
            return Err(invalid(format!("missing parameter `{}` for {}", p.name, spec.id)));
        }
    }
    Ok(())
}
