//! G.0R step 3a (D-28, SPEC §17.4): Git in the shared frontend layer, so GUI and TUI behave the
//! same: Ctrl+G "Mount Git" (address, optional CA file), the read-only indicator of a Git panel,
//! Ctrl+R = `git.fetch` on a Git panel. Offline through the fake `ssh` of the testkit.

use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{GIT_URL, context, fixture, git_server, settle};
use serde_json::json;

fn open(t: &TempDir) -> Frontend {
    let mut fe = Frontend::new(Engine::new(context(t.path())));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn type_in(fe: &mut Frontend, text: &str) {
    fe.dialog.as_mut().and_then(Dialog::field_mut).expect("a text field").push_str(text);
}

fn mount(fe: &mut Frontend, url: &str) {
    key(fe, Mods::CTRL, Key::Char('g'));
    type_in(fe, url);
    key(fe, Mods::NONE, Key::Enter);
}

#[test]
fn ctrl_g_asks_for_an_address_and_a_ca_file() {
    let t = TempDir::new("fe-git-dialog");
    fixture(t.path());
    let mut fe = open(&t);
    key(&mut fe, Mods::CTRL, Key::Char('g'));
    assert_eq!(fe.dialog, Some(Dialog::GitMount { url: String::new(), ca_file: String::new(), on_ca: false }));
    type_in(&mut fe, "https://example.org/x.git");
    key(&mut fe, Mods::NONE, Key::Tab);
    type_in(&mut fe, "/etc/ca.pem");
    assert_eq!(fe.dialog, Some(Dialog::GitMount { url: "https://example.org/x.git".into(), ca_file: "/etc/ca.pem".into(), on_ca: true }));
    key(&mut fe, Mods::NONE, Key::Up);
    assert!(matches!(fe.dialog, Some(Dialog::GitMount { on_ca: false, .. })), "Up/Down switch the field too");
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(fe.dialog, None);
}

#[test]
fn a_mounted_repository_is_marked_read_only_and_ctrl_r_fetches() {
    let t = TempDir::new("fe-git-mount");
    fixture(t.path());
    let server = git_server(t.path());
    let mut fe = open(&t);
    assert_eq!(fe.git_label(0), None, "a local panel has no Git indicator");
    mount(&mut fe, GIT_URL);
    assert_eq!(fe.dialog, None, "{:?}", fe.status);
    let names: Vec<String> = fe.tab(0).view().iter().map(|e| e.name.display_lossy()).collect();
    assert!(names.contains(&"d".to_owned()) && names.contains(&"run.sh".to_owned()), "{names:?}");
    let label = fe.git_label(0).expect("indicator");
    assert!(label.contains("read-only") && label.contains(GIT_URL) && label.contains("main") && label.contains(&server.c1[..8]), "{label}");
    // Ctrl+R on a Git panel fetches: a new commit on the server becomes visible in the refs; the
    // panel stays on the commit it shows.
    let c3 = server.commit_on_main("new.txt", b"new\n");
    key(&mut fe, Mods::CTRL, Key::Char('r'));
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("Fetched")), "{:?}", fe.status);
    let mount_id = fe.tab(0).location.as_ref().map(|l| l.to_json()["mount"].as_str().unwrap().to_owned()).unwrap();
    let refs = fe.cmd("git.refs", json!({"mount": mount_id})).unwrap();
    assert!(refs["refs"].as_array().unwrap().iter().any(|r| r["name"] == "refs/heads/main" && r["commit"] == c3), "{refs}");
    let label = fe.git_label(0).unwrap();
    assert!(label.contains(&server.c1[..8]) && !label.contains("main"), "the panel still shows c1, no longer the tip of main: {label}");
}

#[test]
fn a_bad_address_keeps_the_panel_and_says_why() {
    let t = TempDir::new("fe-git-bad");
    fixture(t.path());
    let mut fe = open(&t);
    mount(&mut fe, "file:///etc");
    assert!(fe.status.as_deref().is_some_and(|s| !s.is_empty()), "an error is shown: {:?}", fe.status);
    assert_eq!(fe.git_label(0), None);
    assert!(matches!(fe.tab(0).location, Some(filecraft_model::Location::Local(_))));
}
