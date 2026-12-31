//! AT-FC-CMD-01, AT-FC-ARC-02/10, AT-FC-SEC-01/04: the command catalog is the single source,
//! unknown/invalid/unimplemented commands never succeed, policy comes from the context.

use std::collections::BTreeSet;

use filecraft_engine::{Context, Engine, catalog};
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

/// Every command ID named in SPEC §11.1, §5a.7 and FC-FILE (plus list_commands/session.inspect).
const SPEC_IDS: &[&str] = &[
    "panel.focus",
    "panel.swap",
    "panel.resize",
    "panel.reset_split",
    "panel.maximize",
    "panel.restore",
    "panel.sync_set",
    "tab.open",
    "tab.close",
    "tab.activate",
    "tab.reorder",
    "nav.goto",
    "nav.enter",
    "nav.parent",
    "nav.back",
    "nav.forward",
    "nav.refresh",
    "nav.mounts",
    "nav.mount_open",
    "nav.list",
    "selection.set",
    "selection.toggle",
    "selection.all",
    "selection.clear",
    "selection.invert",
    "selection.mask",
    "cursor.move",
    "cursor.set",
    "view.mode_set",
    "view.sort_set",
    "view.filter_set",
    "view.hidden_set",
    "view.columns_set",
    "view.density_set",
    "view.colors_set",
    "view.quick_search",
    "file.copy",
    "file.move",
    "file.rename",
    "file.mkdir",
    "file.trash",
    "file.delete",
    "operation.list",
    "operation.status",
    "operation.cancel",
    "operation.pause",
    "operation.resume",
    "operation.set_mode",
    "operation.reorder",
    "operation.resolve_collision",
    "operation.recover",
    "archive.pack",
    "archive.unpack",
    "rename.preview",
    "rename.apply",
    "bookmark.list",
    "bookmark.add",
    "bookmark.edit",
    "bookmark.remove",
    "bookmark.open",
    "file.open",
    "file.open_with",
    "file.execute",
    "file.view",
    "file.edit",
    "association.list",
    "association.set",
    "association.remove",
    "association.reset",
    "viewer.read",
    "viewer.close",
    "viewer.mode_set",
    "viewer.goto",
    "theme.list",
    "theme.get",
    "theme.apply",
    "theme.preview",
    "theme.clone",
    "theme.set_token",
    "theme.import",
    "theme.export",
    "theme.reset",
    "settings.get",
    "settings.set",
    "settings.reset",
    "session.restore",
    "session.save",
    "keymap.list",
    "keymap.bind",
    "keymap.unbind",
    "keymap.reset",
    "clipboard.copy_name",
    "clipboard.copy_path",
    "toolbar.configure",
    "ui.dialog_open",
    "ui.dialog_close",
    "file.read",
    "file.write",
    "file.write_begin",
    "file.write_chunk",
    "file.write_commit",
    "file.write_abort",
    "file.stat",
    "file.find",
    // Git mounts (SPEC §17.4, D-37).
    "git.mount",
    "git.open",
    "git.refs",
    "git.log",
    "git.fetch",
    "git.prefetch",
    "git.mounts",
    "git.unmount",
    "git.cache_remove",
    "sandbox.create",
    "sandbox.open",
    "sandbox.close",
    "sandbox.list",
    "sandbox.inspect",
    "sandbox.diff",
    "sandbox.journal",
    "sandbox.validate",
    "sandbox.commit",
    "sandbox.discard",
    "sandbox.remove",
    "review.open",
    "review.close",
    "review.filter_set",
    "tree.children",
    // D-39 Ctrl+O.
    "shell.open",
    // D-48 the built-in terminal.
    "terminal.open",
    // D-55 the local web server.
    "serve.start",
    "serve.stop",
    "serve.status",
    "list_commands",
    "session.inspect",
];

#[test]
fn catalog_ids_are_unique_and_cover_the_spec() {
    let ids: Vec<_> = catalog().iter().map(|c| c.id).collect();
    let unique: BTreeSet<_> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "duplicate command ids");
    let spec: BTreeSet<_> = SPEC_IDS.iter().copied().collect();
    assert_eq!(unique, spec, "catalog and SPEC disagree");
}

#[test]
fn list_commands_comes_from_the_catalog_and_marks_availability() {
    let mut e = Engine::new(Context::headless_cli());
    let v = run(&mut e, "list_commands", json!({}));
    let listed = v["data"]["commands"].as_array().unwrap();
    assert_eq!(listed.len(), catalog().len());
    let goto = listed.iter().find(|c| c["id"] == "nav.goto").unwrap();
    assert_eq!(goto["scope"], "read");
    assert_eq!(goto["available"], true);
    let dialog = listed.iter().find(|c| c["id"] == "ui.dialog_open").unwrap();
    assert_eq!(dialog["ui_only"], true);
    assert_eq!(dialog["available"], false, "UI-only commands are unavailable headless");
}

#[test]
fn unknown_command_and_bad_envelope() {
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "nav.teleport", json!({}))), "unknown_command");
    let raw: Value = serde_json::from_str(&e.execute_json("{oops")).unwrap();
    assert_eq!(raw["status"], "error");
    assert_eq!(code(&raw), "invalid_request");
    assert_eq!(raw["request_id"], "");
}

#[test]
fn no_command_fakes_success_when_not_implemented() {
    let mut e = Engine::new(Context::headless_cli());
    for spec in catalog().iter().filter(|c| !c.implemented) {
        let v = run(&mut e, spec.id, json!({}));
        assert_eq!(v["status"], "error", "{} must not succeed", spec.id);
        let c = code(&v);
        assert!(["unimplemented", "unsupported_context", "policy_denied"].contains(&c), "{}: unexpected {c}", spec.id);
    }
}

#[test]
fn ui_only_commands_are_unsupported_headless() {
    let mut e = Engine::new(Context::headless_cli());
    for id in ["ui.dialog_open", "review.open", "panel.resize"] {
        assert_eq!(code(&run(&mut e, id, json!({}))), "unsupported_context", "{id}");
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn write_and_launch_scopes_are_denied_by_context_not_by_payload() {
    let t = filecraft_testkit::TempDir::new("catauto");
    let mut e = Engine::new(automation(t.path(), &[])); // `--root` alone: deny-all for automation
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"allow_write": true}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.execute", json!({}))), "policy_denied");
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "file.execute", json!({}))), "policy_denied", "launch is default deny (FC-OPEN-05)");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn sandbox_owner_commands_are_denied_to_automation() {
    let t = filecraft_testkit::TempDir::new("catauto2");
    let mut e = Engine::new(automation(t.path(), &[]));
    for id in ["sandbox.commit", "sandbox.discard", "sandbox.create", "sandbox.validate"] {
        assert_eq!(code(&run(&mut e, id, json!({}))), "policy_denied", "{id}");
    }
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
