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

// --- G.0R step 3b: the commit picker (Alt+C) over `git.log` --------------------------------

fn rows(fe: &Frontend) -> Vec<String> {
    fe.git_commit_rows().iter().map(|r| format!("{} {}", r["kind"].as_str().unwrap(), r["label"].as_str().unwrap())).collect()
}

#[test]
fn git_log_lists_commits_and_finds_by_message_author_or_hash_without_the_network() {
    let t = TempDir::new("fe-git-log");
    fixture(t.path());
    let server = git_server(t.path());
    let mut fe = open(&t);
    mount(&mut fe, GIT_URL);
    let id = fe.git_mount_of_panel(0).unwrap();
    let all = fe.cmd("git.log", json!({"mount": id})).unwrap();
    let commits: Vec<&str> = all["commits"].as_array().unwrap().iter().map(|c| c["commit"].as_str().unwrap()).collect();
    assert_eq!(commits.len(), 2, "{all}");
    assert!(commits.contains(&server.c1.as_str()) && commits.contains(&server.c2.as_str()));
    let c = all["commits"].as_array().unwrap().iter().find(|c| c["commit"] == server.c2.as_str()).unwrap();
    assert_eq!((c["subject"].as_str(), c["author"].as_str()), (Some("two"), Some("Fixture")));
    assert!(c["time"].as_u64().is_some_and(|s| s > 1_700_000_000), "{c}");
    assert_eq!(c["refs"], json!(["dev"]));
    let log_before = server.ssh_calls();
    let found = fe.cmd("git.log", json!({"mount": id, "query": "TWO"})).unwrap();
    assert_eq!(found["commits"].as_array().unwrap().len(), 1, "message, case aside: {found}");
    let found = fe.cmd("git.log", json!({"mount": id, "query": "fixture"})).unwrap();
    assert_eq!(found["commits"].as_array().unwrap().len(), 2, "author");
    let found = fe.cmd("git.log", json!({"mount": id, "query": &server.c1[..7]})).unwrap();
    assert_eq!(found["commits"][0]["commit"], server.c1.as_str(), "hash prefix");
    let found = fe.cmd("git.log", json!({"mount": id, "query": "--all; rm -rf"})).unwrap();
    assert!(found["commits"].as_array().unwrap().is_empty(), "the query is only text to match, never git syntax");
    assert_eq!(fe.cmd("git.log", json!({"mount": id, "limit": 1})).unwrap()["more"], true);
    assert_eq!(server.ssh_calls(), log_before, "no connection for the log");
}

#[test]
fn alt_c_picks_a_branch_tag_or_commit_by_typing() {
    let t = TempDir::new("fe-git-pick");
    fixture(t.path());
    let server = git_server(t.path());
    let mut fe = open(&t);
    key(&mut fe, Mods::ALT, Key::Char('c'));
    assert_eq!(fe.dialog, None, "outside a Git panel Alt+C does nothing");
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("Git")), "{:?}", fe.status);
    mount(&mut fe, GIT_URL);
    key(&mut fe, Mods::ALT, Key::Char('c'));
    assert!(matches!(fe.dialog, Some(Dialog::GitCommits { .. })), "{:?}", fe.dialog);
    assert_eq!(rows(&fe), ["branch dev", "branch main", "tag light", "tag v1", "commit two", "commit one"], "refs first, then commits");
    // Typing and Backspace in the field are each frontend's own (TUI field, GUI text box).
    type_in(&mut fe, "wo");
    assert_eq!(rows(&fe), ["commit two"], "typing narrows: {:?}", fe.dialog);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, None);
    let shown = fe.tab(0).location.as_ref().unwrap().to_json();
    assert_eq!(shown["commit"], server.c2.as_str());
    assert!(fe.git_label(0).unwrap().contains("dev"), "{:?}", fe.git_label(0));
    // Arrows and Enter: back to v1.
    key(&mut fe, Mods::ALT, Key::Char('c'));
    type_in(&mut fe, "v");
    assert_eq!(rows(&fe), ["branch dev", "tag v1"], "names hold the text");
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.tab(0).location.as_ref().unwrap().to_json()["commit"], server.c1.as_str());
}

// --- G.0R step 3c: mounts and cache (Alt+G), prefetch, unmount -----------------------------

#[test]
fn alt_g_lists_mounts_and_caches_prefetches_unmounts_and_removes() {
    let t = TempDir::new("fe-git-manage");
    fixture(t.path());
    let _server = git_server(t.path());
    let mut fe = open(&t);
    mount(&mut fe, GIT_URL);
    key(&mut fe, Mods::ALT, Key::Char('g'));
    assert!(matches!(fe.dialog, Some(Dialog::GitMounts { .. })), "{:?}", fe.dialog);
    let r = fe.git_mount_rows();
    assert_eq!(r.len(), 1);
    assert_eq!((r[0]["url"].as_str(), r[0]["mounted"].as_bool()), (Some(GIT_URL), Some(true)));
    assert!(r[0]["bytes"].as_u64().is_some_and(|b| b > 0));
    // P: download the files of the directory the active panel shows.
    key(&mut fe, Mods::NONE, Key::Char('p'));
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("Downloaded")), "{:?}", fe.status);
    // U while a panel shows the mount: refused, says why.
    key(&mut fe, Mods::NONE, Key::Char('u'));
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("panel")), "{:?}", fe.status);
    key(&mut fe, Mods::NONE, Key::Escape);
    fe.cmd("nav.goto", json!({"location": {"kind": "local", "path": t.path().join("a").to_str().unwrap()}})).unwrap();
    settle(&mut fe);
    key(&mut fe, Mods::ALT, Key::Char('g'));
    key(&mut fe, Mods::NONE, Key::Char('u'));
    assert_eq!(fe.git_mount_rows()[0]["mounted"], false, "unmounted, the cache stays");
    // Del asks once more, the second Del removes the cache.
    key(&mut fe, Mods::NONE, Key::Delete);
    assert!(matches!(fe.dialog, Some(Dialog::GitMounts { confirm: true, .. })));
    assert_eq!(fe.git_mount_rows().len(), 1, "not yet");
    key(&mut fe, Mods::NONE, Key::Delete);
    assert!(fe.git_mount_rows().is_empty(), "removed");
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(fe.dialog, None);
}

#[test]
fn enter_in_alt_g_opens_a_cached_repository_again() {
    let t = TempDir::new("fe-git-reopen");
    fixture(t.path());
    let _server = git_server(t.path());
    let mut fe = open(&t);
    mount(&mut fe, GIT_URL);
    fe.cmd("nav.goto", json!({"location": {"kind": "local", "path": t.path().join("a").to_str().unwrap()}})).unwrap();
    settle(&mut fe);
    key(&mut fe, Mods::ALT, Key::Char('g'));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, None);
    assert!(fe.git_label(0).is_some_and(|l| l.contains("main")), "{:?} {:?}", fe.git_label(0), fe.status);
}

// --- D-46: a Git bookmark remembers the commit and the directory; after a restart it opens
// --- from the cache by itself (no connection); with a CA file it asks first (Ctrl+G prefilled).

fn here_json(fe: &Frontend) -> serde_json::Value {
    fe.tab(0).location.as_ref().unwrap().to_json()
}

#[test]
fn ctrl_b_on_a_git_panel_keeps_commit_and_directory_and_reopens_from_the_cache_after_a_restart() {
    let t = TempDir::new("fe-git-bookmark");
    fixture(t.path());
    let server = git_server(t.path());
    let config = t.path().join("config");
    let start = |t: &TempDir| {
        let mut fe = Frontend::new(Engine::new(context(t.path()).with_config_dir(t.path().join("config"))));
        fe.open(&t.path().join("a"), &t.path().join("b"));
        settle(&mut fe);
        fe
    };
    let mut fe = start(&t);
    mount(&mut fe, GIT_URL);
    let id = fe.git_mount_of_panel(0).unwrap();
    fe.cmd("git.open", json!({"mount": id, "revision": "dev"})).unwrap();
    fe.cmd("nav.goto", json!({"location": {"kind": "git", "mount": id, "commit": server.c2, "rel": "/d"}})).unwrap();
    settle(&mut fe);
    key(&mut fe, Mods::CTRL, Key::Char('b'));
    type_in(&mut fe, "dev d");
    key(&mut fe, Mods::NONE, Key::Enter);
    let marks = fe.cmd("bookmark.list", json!({})).unwrap();
    let b = &marks["bookmarks"][0];
    assert_eq!(b["git"], json!({"url": GIT_URL, "rev": server.c2, "path": "/d"}), "address, commit and directory: {b}");
    drop(fe);
    assert!(config.is_dir());
    // A new start: the bookmark mounts the cache again, without a connection.
    let calls = server.ssh_calls().len();
    let mut fe = start(&t);
    key(&mut fe, Mods::CTRL, Key::Char('d'));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, None, "{:?}", fe.status);
    let here = here_json(&fe);
    assert_eq!((here["kind"].as_str(), here["commit"].as_str(), here["rel"].as_str()), (Some("git"), Some(server.c2.as_str()), Some("/d")), "{here}");
    assert_eq!(server.ssh_calls().len(), calls, "opened from the cache, no connection");
    // Ctrl+R brings the server's state.
    key(&mut fe, Mods::CTRL, Key::Char('r'));
    assert!(server.ssh_calls().len() > calls, "Ctrl+R fetches");
}

#[test]
fn a_git_bookmark_with_a_ca_file_asks_with_mount_git_prefilled() {
    let t = TempDir::new("fe-git-bookmark-ca");
    fixture(t.path());
    std::fs::write(t.path().join("ca.pem"), b"not used").unwrap();
    let mut fe = open(&t);
    let ca = t.path().join("ca.pem").display().to_string();
    fe.cmd("bookmark.add", json!({"label": "Corp", "git": {"url": "https://git.example.org/x.git", "ca_file": ca, "rev": "main", "path": "/src"}}))
        .unwrap();
    key(&mut fe, Mods::CTRL, Key::Char('d'));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, Some(Dialog::GitMount { url: "https://git.example.org/x.git".into(), ca_file: ca, on_ca: false }), "{:?}", fe.status);
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(fe.dialog, None, "Esc: nothing mounted");
    assert_eq!(fe.git_label(0), None);
}

#[test]
fn a_git_mount_is_served_from_a_copy_of_the_commit() {
    let t = TempDir::new("fe-git-web");
    fixture(t.path());
    let _server = git_server(t.path());
    let ctx = context(t.path()).with_spool_dir(t.path().join("spool"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    mount(&mut fe, GIT_URL);
    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(matches!(&fe.dialog, Some(Dialog::WebServer { source, .. }) if source == "git"), "{:?}", fe.dialog);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, Some(Dialog::WebInfo), "{:?}", fe.status);
    let copy = std::fs::read_dir(t.path().join("spool/serve")).unwrap().next().unwrap().unwrap().path();
    assert!(copy.join("files/run.sh").is_file() && copy.join("files/d").is_dir());
    key(&mut fe, Mods::NONE, Key::Escape);
    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(!copy.exists(), "stopping removes the copy");
}
