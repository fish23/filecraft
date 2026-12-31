//! G.0R step 2 (SPEC §17.4, D-37): Git mounts through the command catalog — mount, commit
//! choice, read-only tree navigation, F3 content, F5 copy out, fetch, prefetch, unmount, cache
//! removal and quota, and what automation may not do. Offline: fake `ssh` + local upload-pack.

use std::os::unix::fs::PermissionsExt;

use filecraft_engine::{Context, Engine, GitSetup};
use filecraft_testkit::TempDir;
use filecraft_testkit::git::{GitServer, HttpsServer, LATIN1_NAME, SshMode, TestCa, big_content, system_git};
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert!(v["status"] == "ok" || v["status"] == "accepted", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn entries(e: &mut Engine, panel: &str) -> Vec<Value> {
    ok(e, "nav.list", json!({"target": {"panel": panel}}))["entries"].as_array().unwrap().clone()
}

fn names(e: &mut Engine, panel: &str) -> Vec<String> {
    entries(e, panel)
        .iter()
        .map(|x| x["name"].as_str().map(str::to_owned).unwrap_or_else(|| format!("hex:{}", x["name_bytes_hex"].as_str().unwrap())))
        .collect()
}

fn location(e: &mut Engine, panel: usize) -> Value {
    let s = ok(e, "session.inspect", json!({}));
    let p = &s["panels"][panel];
    p["tabs"][p["active_tab"].as_u64().unwrap_or(0) as usize]["location"].clone()
}

struct F {
    t: TempDir,
    server: GitServer,
    cache: std::path::PathBuf,
    e: Engine,
}

fn setup_with(t: &TempDir, server: &GitServer, quota: u64) -> GitSetup {
    GitSetup {
        git: system_git(),
        ssh: server.ssh.clone(),
        known_hosts: t.file("known_hosts", b""),
        identity_agent: None,
        state_dir: t.dir("git-state"),
        cache_dir: t.dir("git-cache"),
        quota_bytes: quota,
    }
}

/// Left panel: nothing yet; right panel: the local directory `out/`.
fn fixture(tag: &str) -> F {
    let t = TempDir::new(tag);
    let server = GitServer::new(&t, "src");
    t.dir("out");
    t.dir("journal");
    let setup = setup_with(&t, &server, 2 << 30);
    let cache = setup.cache_dir.clone();
    let mut e = Engine::new(Context::headless_cli().with_journal_dir(t.path().join("journal")).with_git(setup));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&t.path().join("out"))}));
    F { t, server, cache, e }
}

fn mount(f: &mut F) -> Value {
    ok(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": f.server.url()}))
}

#[test]
fn mounting_shows_the_default_branch_read_only_in_the_panel() {
    let mut f = fixture("egit-mount");
    let m = mount(&mut f);
    let id = m["mount"].as_str().expect("mount id").to_owned();
    assert_eq!(id.len(), 16, "{m}");
    assert_eq!(m["url"], f.server.url());
    assert_eq!(m["head"], "refs/heads/main");
    assert_eq!(m["commit"], f.server.c1);
    assert_eq!(m["cached"], false, "a new cache");
    let refs: Vec<&str> = m["refs"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(refs.len(), 4, "{refs:?}");
    assert!(refs.contains(&"refs/heads/dev") && refs.contains(&"refs/tags/v1"));
    assert_eq!(location(&mut f.e, 0), json!({"kind": "git", "mount": id, "commit": f.server.c1, "rel": "/"}));
    let mut got = names(&mut f.e, "left");
    got.sort();
    let latin1 = format!("hex:{}", LATIN1_NAME.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let mut want = vec!["big.bin".to_owned(), "d".into(), "link".into(), "run.sh".into(), "sub".into(), latin1];
    want.sort();
    assert_eq!(got, want);
    let list = entries(&mut f.e, "left");
    let by = |n: &str| list.iter().find(|x| x["name"] == n).unwrap().clone();
    assert_eq!(by("d")["kind"], "dir");
    assert_eq!(by("link")["kind"], "symlink");
    assert_eq!(by("sub")["kind"], "other", "a submodule is shown but is not a directory");
    assert_eq!(by("big.bin")["size"], "unknown", "no blob was downloaded to list the directory");
    assert_eq!(by("run.sh")["mode"]["known"], 0o755);
    assert_eq!(by("big.bin")["mode"]["known"], 0o644);
    assert_eq!(f.server.ssh_calls().len(), 1, "one connection: the clone");
}

#[test]
fn navigation_follows_the_tree_and_stops_at_the_commit_root() {
    let mut f = fixture("egit-nav");
    mount(&mut f);
    ok(&mut f.e, "cursor.set", json!({"target": {"panel": "left"}, "name": "d"}));
    ok(&mut f.e, "nav.enter", json!({"target": {"panel": "left"}}));
    assert_eq!(names(&mut f.e, "left"), ["a.txt"]);
    assert_eq!(location(&mut f.e, 0)["rel"], "/d");
    ok(&mut f.e, "nav.parent", json!({"target": {"panel": "left"}}));
    assert_eq!(location(&mut f.e, 0)["rel"], "/");
    let before = location(&mut f.e, 0);
    let _ = run(&mut f.e, "nav.parent", json!({"target": {"panel": "left"}}));
    assert_eq!(location(&mut f.e, 0), before, "the commit root has no parent");
    ok(&mut f.e, "cursor.set", json!({"target": {"panel": "left"}, "name": "sub"}));
    let v = run(&mut f.e, "nav.enter", json!({"target": {"panel": "left"}}));
    assert_eq!(location(&mut f.e, 0), before, "a submodule is not entered: {v}");
}

#[test]
fn another_commit_is_chosen_by_branch_tag_or_id_and_nothing_else() {
    let mut f = fixture("egit-open");
    let id = mount(&mut f)["mount"].as_str().unwrap().to_owned();
    let d = ok(&mut f.e, "git.open", json!({"target": {"panel": "left"}, "mount": id, "revision": "dev"}));
    assert_eq!(d["commit"], f.server.c2);
    assert!(names(&mut f.e, "left").contains(&"dev.txt".to_owned()));
    for rev in ["v1", &f.server.c1[..10]] {
        ok(&mut f.e, "git.open", json!({"target": {"panel": "left"}, "mount": id, "revision": rev}));
        assert_eq!(location(&mut f.e, 0)["commit"], f.server.c1, "{rev}");
    }
    for rev in ["main~1", "--output=x", ""] {
        let v = run(&mut f.e, "git.open", json!({"target": {"panel": "left"}, "mount": id, "revision": rev}));
        assert_eq!(code(&v), "invalid_params", "{rev:?}: {v}");
    }
    let v = run(&mut f.e, "git.open", json!({"target": {"panel": "left"}, "mount": id, "revision": "deadbeef"}));
    assert_eq!(code(&v), "not_found", "{v}");
    let v = run(&mut f.e, "git.open", json!({"target": {"panel": "left"}, "mount": "ffffffffffffffff", "revision": "main"}));
    assert_eq!(code(&v), "not_found", "unknown mount: {v}");
    let r = ok(&mut f.e, "git.refs", json!({"mount": id}));
    assert_eq!(r["head"], "refs/heads/main");
    assert_eq!(r["refs"].as_array().unwrap().len(), 4);
}

#[test]
fn a_git_mount_is_read_only() {
    let mut f = fixture("egit-ro");
    mount(&mut f);
    let root = location(&mut f.e, 0);
    let mut file = root.clone();
    file["rel"] = json!("/new.txt");
    let v = run(&mut f.e, "file.write", json!({"location": file, "text": "x"}));
    assert_eq!(code(&v), "unsupported", "{v}");
    let v = run(&mut f.e, "file.mkdir", json!({"target": {"panel": "left"}, "name": "x"}));
    assert_eq!(code(&v), "unsupported", "{v}");
    let mut big = root.clone();
    big["rel"] = json!("/big.bin");
    let v = run(&mut f.e, "file.delete", json!({"sources": [big.clone()], "confirm": true}));
    assert_eq!(code(&v), "unsupported", "{v}");
    let v = run(&mut f.e, "file.move", json!({"sources": [big], "dest": loc(&f.t.path().join("out"))}));
    assert_eq!(code(&v), "unsupported", "moving out would delete in the mount: {v}");
    let v = run(&mut f.e, "file.copy", json!({"sources": [loc(&f.server.src.join("dev.txt"))], "dest": root}));
    assert!(code(&v) == "unsupported" || code(&v) == "not_found", "copying into the mount: {v}");
}

#[test]
fn file_read_streams_the_blob_once() {
    let mut f = fixture("egit-read");
    mount(&mut f);
    let mut big = location(&mut f.e, 0);
    big["rel"] = json!("/big.bin");
    let r = ok(&mut f.e, "file.read", json!({"location": big, "offset": 1000, "length": 64}));
    let want: String = big_content()[1000..1064].iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(r["bytes_hex"].as_str().unwrap_or_else(|| r["text"].as_str().unwrap()), want);
    assert_eq!(r["eof"], false);
    let mut a = location(&mut f.e, 0);
    a["rel"] = json!("/d/a.txt");
    assert_eq!(ok(&mut f.e, "file.read", json!({"location": a}))["text"], "hello\n");
    let calls = f.server.ssh_calls().len();
    ok(&mut f.e, "file.read", json!({"location": big, "offset": 0, "length": 8}));
    assert_eq!(f.server.ssh_calls().len(), calls, "a blob read once is in the cache");
    let s = ok(&mut f.e, "file.stat", json!({"location": big}));
    assert_eq!(s["entry"]["size"]["known"], 300_000, "the size is known once the blob is cached: {s}");
}

#[test]
fn copy_out_writes_files_modes_and_links_with_one_connection_for_all_blobs() {
    let mut f = fixture("egit-copy");
    mount(&mut f);
    let root = location(&mut f.e, 0);
    let at = |rel: &str| {
        let mut l = root.clone();
        l["rel"] = json!(rel);
        l
    };
    let out = f.t.path().join("out");
    ok(&mut f.e, "file.copy", json!({"sources": [at("/d"), at("/big.bin"), at("/run.sh"), at("/link")], "dest": loc(&out)}));
    assert_eq!(std::fs::read(out.join("d/a.txt")).unwrap(), b"hello\n");
    assert_eq!(std::fs::read(out.join("big.bin")).unwrap(), big_content());
    assert_eq!(std::fs::metadata(out.join("run.sh")).unwrap().permissions().mode() & 0o111, 0o111, "executable stays executable");
    assert_eq!(std::fs::read_link(out.join("link")).unwrap(), std::path::Path::new("d/a.txt"));
    assert_eq!(f.server.ssh_calls().len(), 2, "clone + one prefetch for every blob of the copy: {:?}", f.server.ssh_calls());
    assert!(std::fs::read_dir(&out).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".filecraft-")), "no staging left");
    let v = run(&mut f.e, "file.copy", json!({"sources": [at("/sub")], "dest": loc(&out)}));
    assert!(!out.join("sub").exists(), "a submodule is not copied: {v}");
}

#[test]
fn fetch_brings_new_commits_and_prefetch_makes_sizes_known() {
    let mut f = fixture("egit-fetch");
    let id = mount(&mut f)["mount"].as_str().unwrap().to_owned();
    let c3 = f.server.commit_on_main("new.txt", b"new\n");
    let r = ok(&mut f.e, "git.fetch", json!({"mount": id}));
    let main = r["refs"].as_array().unwrap().iter().find(|x| x["name"] == "refs/heads/main").unwrap().clone();
    assert_eq!(main["commit"], c3);
    assert_eq!(location(&mut f.e, 0)["commit"], f.server.c1, "a panel stays on the commit it shows");
    let calls = f.server.ssh_calls().len();
    let here = location(&mut f.e, 0);
    let p = ok(&mut f.e, "git.prefetch", json!({"location": here}));
    assert_eq!(p["blobs"], 4, "{p}");
    assert_eq!(f.server.ssh_calls().len(), calls + 1, "one connection for the directory");
    ok(&mut f.e, "nav.refresh", json!({"target": {"panel": "left"}}));
    let list = entries(&mut f.e, "left");
    assert_eq!(list.iter().find(|x| x["name"] == "big.bin").unwrap()["size"]["known"], 300_000);
}

#[test]
fn unmount_keeps_the_cache_and_a_new_mount_reuses_it() {
    let mut f = fixture("egit-unmount");
    let id = mount(&mut f)["mount"].as_str().unwrap().to_owned();
    let v = run(&mut f.e, "git.unmount", json!({"mount": id}));
    assert_eq!(code(&v), "busy", "a panel still shows the mount: {v}");
    ok(&mut f.e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(f.t.path())}));
    ok(&mut f.e, "git.unmount", json!({"mount": id}));
    let mut gone = json!({"kind": "git", "mount": id, "commit": f.server.c1, "rel": "/"});
    let v = run(&mut f.e, "nav.goto", json!({"target": {"panel": "left"}, "location": gone.clone()}));
    assert_eq!(code(&v), "not_found", "{v}");
    gone["rel"] = json!("/big.bin");
    assert_eq!(code(&run(&mut f.e, "file.read", json!({"location": gone}))), "not_found");
    let listed = ok(&mut f.e, "git.mounts", json!({}));
    assert_eq!(listed["mounts"].as_array().unwrap().len(), 0);
    let cache = listed["caches"].as_array().unwrap();
    assert_eq!(cache.len(), 1, "{listed}");
    assert_eq!(
        (cache[0]["mount"].as_str(), cache[0]["url"].as_str(), cache[0]["mounted"].as_bool()),
        (Some(id.as_str()), Some(f.server.url().as_str()), Some(false))
    );
    assert!(cache[0]["bytes"].as_u64().unwrap() > 0);
    let again = mount(&mut f);
    assert_eq!(again["mount"], id, "the same address is the same mount");
    assert_eq!(again["cached"], true);
    assert_eq!(f.server.ssh_calls().len(), 2, "clone, then a fetch instead of a second clone");
}

#[test]
fn cache_removal_needs_the_id_and_an_unmounted_cache() {
    let mut f = fixture("egit-remove");
    let id = mount(&mut f)["mount"].as_str().unwrap().to_owned();
    let v = run(&mut f.e, "git.cache_remove", json!({"mount": id, "confirm": id}));
    assert_eq!(code(&v), "busy", "mounted: {v}");
    ok(&mut f.e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(f.t.path())}));
    ok(&mut f.e, "git.unmount", json!({"mount": id}));
    let v = run(&mut f.e, "git.cache_remove", json!({"mount": id, "confirm": "yes"}));
    assert_eq!(code(&v), "invalid_params", "the confirmation is the id: {v}");
    ok(&mut f.e, "git.cache_remove", json!({"mount": id, "confirm": id}));
    assert_eq!(std::fs::read_dir(&f.cache).unwrap().count(), 0, "nothing of the cache is left");
    assert_eq!(ok(&mut f.e, "git.mounts", json!({}))["caches"].as_array().unwrap().len(), 0);
    let m = mount(&mut f);
    assert_eq!(m["cached"], false);
}

#[test]
fn the_quota_evicts_the_least_recently_used_unmounted_cache() {
    let t = TempDir::new("egit-quota");
    let a = GitServer::new(&t, "srca");
    let b = GitServer::new(&t, "srcb");
    t.dir("journal");
    // Both fake servers log separately but either program serves any path.
    let setup = GitSetup { quota_bytes: 1, ..setup_with(&t, &a, 1) };
    let cache = setup.cache_dir.clone();
    let mut e = Engine::new(Context::headless_cli().with_journal_dir(t.path().join("journal")).with_git(setup));
    let ma = ok(&mut e, "git.mount", json!({"target": {"panel": "left"}, "url": a.url()}));
    assert_eq!(ma["evicted"], json!([]), "a mounted cache is never evicted");
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(t.path())}));
    ok(&mut e, "git.unmount", json!({"mount": ma["mount"]}));
    let mb = ok(&mut e, "git.mount", json!({"target": {"panel": "right"}, "url": b.url()}));
    assert_eq!(mb["evicted"], json!([ma["mount"]]), "{mb}");
    let caches = ok(&mut e, "git.mounts", json!({}))["caches"].clone();
    assert_eq!(caches.as_array().unwrap().iter().map(|c| c["mount"].clone()).collect::<Vec<_>>(), vec![mb["mount"].clone()]);
    assert_eq!(ok(&mut e, "git.mounts", json!({}))["quota_bytes"], 1);
    assert!(std::fs::read_dir(&cache).unwrap().all(|x| !x.unwrap().file_name().to_string_lossy().starts_with(ma["mount"].as_str().unwrap())));
}

#[test]
fn ssh_and_address_failures_are_structured_and_leave_no_mount() {
    let mut f = fixture("egit-fail");
    for (mode, want) in
        [(SshMode::HostKeyUnknown, "host_key_unknown"), (SshMode::HostKeyChanged, "host_key_changed"), (SshMode::Denied, "authentication_required")]
    {
        f.server.set_mode(mode);
        let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": f.server.url()}));
        assert_eq!(code(&v), want, "{v}");
        assert_eq!(ok(&mut f.e, "git.mounts", json!({}))["mounts"].as_array().unwrap().len(), 0);
    }
    f.server.set_mode(SshMode::Serve);
    for (url, want) in [
        ("http://github.com/fish23/filecraft", "unsupported"),
        ("file:///tmp/x", "unsupported"),
        ("ssh://-oProxyCommand=x/y", "invalid_params"),
        ("https://u:p@github.com/x", "invalid_params"),
    ] {
        let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": url}));
        assert_eq!(code(&v), want, "{url}: {v}");
    }
    assert!(f.server.ssh_calls().len() == 3, "refused addresses never start ssh");
}

#[test]
fn without_git_the_commands_say_so_and_everything_else_works() {
    let t = TempDir::new("egit-nogit");
    let server = GitServer::new(&t, "src");
    let setup = GitSetup { git: t.path().join("no/git"), ..setup_with(&t, &server, 1 << 30) };
    let mut e = Engine::new(Context::headless_cli().with_git(setup));
    let v = run(&mut e, "git.mount", json!({"target": {"panel": "left"}, "url": server.url()}));
    assert_eq!(code(&v), "unsupported", "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("git"), "{v}");
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(t.path())}));
    let mut plain = Engine::new(Context::headless_cli());
    let v = run(&mut plain, "git.mount", json!({"target": {"panel": "left"}, "url": server.url()}));
    assert_eq!(code(&v), "unsupported", "no Git setup at all: {v}");
}

#[test]
fn the_catalog_publishes_the_git_commands_and_automation_may_not_mount() {
    let mut e = Engine::new(Context::headless_cli());
    let cmds = ok(&mut e, "list_commands", json!({}))["commands"].as_array().unwrap().clone();
    let spec = |id: &str| cmds.iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("{id}")).clone();
    for id in ["git.mount", "git.open", "git.refs", "git.log", "git.fetch", "git.prefetch", "git.mounts", "git.unmount", "git.cache_remove"] {
        assert_eq!(spec(id)["implemented"], true, "{id}");
    }
    for id in ["git.mount", "git.fetch", "git.prefetch", "git.unmount", "git.cache_remove"] {
        assert_eq!(spec(id)["scope"], "owner", "{id} changes the cache or reaches the network");
    }
    for id in ["git.open", "git.refs", "git.log", "git.mounts"] {
        assert_eq!(spec(id)["scope"], "read", "{id}");
    }
}

// --- anonymous HTTPS (D-38) ------------------------------------------------------------------

#[test]
fn a_public_https_repository_mounts_with_its_explicitly_trusted_ca() {
    let mut f = fixture("egit-https");
    let ca = TestCa::new(&f.t, "a");
    let server = HttpsServer::start(&f.t, "a", f.t.path(), &ca, None);
    let m = ok(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": server.url("src"), "ca_file": ca.ca.to_str().unwrap()}));
    assert_eq!(m["commit"], f.server.c1);
    assert_eq!(m["url"], server.url("src"));
    assert!(names(&mut f.e, "left").contains(&"big.bin".to_owned()));
    let root = location(&mut f.e, 0);
    let mut big = root.clone();
    big["rel"] = json!("/big.bin");
    ok(&mut f.e, "file.copy", json!({"sources": [big], "dest": loc(&f.t.path().join("out"))}));
    assert_eq!(std::fs::read(f.t.path().join("out/big.bin")).unwrap(), big_content());
    assert!(f.server.ssh_calls().is_empty(), "no SSH for an HTTPS mount");
    let id = m["mount"].as_str().unwrap().to_owned();
    ok(&mut f.e, "git.fetch", json!({"mount": id}));
}

#[test]
fn https_trust_is_explicit_and_redirects_are_refused() {
    let mut f = fixture("egit-https-trust");
    let ca = TestCa::new(&f.t, "a");
    let server = HttpsServer::start(&f.t, "a", f.t.path(), &ca, None);
    let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": server.url("src")}));
    assert_eq!(code(&v), "certificate_invalid", "the test CA is not trusted by default: {v}");
    for bad in ["relative/ca.pem", "/no/such/ca.pem"] {
        let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": server.url("src"), "ca_file": bad}));
        assert_eq!(code(&v), "invalid_params", "{bad}: {v}");
    }
    let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": f.server.url(), "ca_file": ca.ca.to_str().unwrap()}));
    assert_eq!(code(&v), "invalid_params", "a CA file belongs to HTTPS only: {v}");
    let target = HttpsServer::start(&f.t, "target", f.t.path(), &ca, None);
    let redir = HttpsServer::start(&f.t, "redir", f.t.path(), &ca, Some(&format!("https://127.0.0.1:{}", target.port)));
    let v = run(&mut f.e, "git.mount", json!({"target": {"panel": "left"}, "url": redir.url("src"), "ca_file": ca.ca.to_str().unwrap()}));
    assert_eq!(code(&v), "redirect_refused", "{v}");
    assert!(target.requests().is_empty());
    assert_eq!(ok(&mut f.e, "git.mounts", json!({}))["mounts"].as_array().unwrap().len(), 0);
}

/// D-39: a bookmark is a place (`location`) or a public repository (`git {url, ca_file?, rev?}`)
/// under a name; the list is sorted by name and says which kind; opening a Git bookmark mounts
/// it once and later reuses the mount without a new connection.
#[test]
fn git_bookmarks_mount_once_and_list_by_name_d39() {
    let t = TempDir::new("egit-bookmarks");
    let server = GitServer::new(&t, "src");
    t.dir("out");
    let setup = setup_with(&t, &server, 2 << 30);
    let ctx = Context::headless_cli().with_journal_dir(t.dir("journal")).with_config_dir(t.path().join("config")).with_git(setup);
    let mut e = Engine::new(ctx);
    let left = json!({"panel": "left"});
    for bad in [
        json!({"label": "x", "git": {"url": "https://user:secret@example.org/r.git"}}),
        json!({"label": "x", "git": {"url": server.url()}, "location": loc(t.path())}),
        json!({"label": "x", "git": {}}),
        json!({"label": "", "location": loc(t.path())}),
    ] {
        assert_eq!(code(&run(&mut e, "bookmark.add", bad.clone())), "invalid_params", "{bad}");
    }
    let id = ok(&mut e, "bookmark.add", json!({"label": "src repo", "git": {"url": server.url(), "rev": "dev"}}))["id"].as_str().unwrap().to_owned();
    ok(&mut e, "bookmark.add", json!({"label": "Out", "location": loc(&t.path().join("out"))}));
    let list = ok(&mut e, "bookmark.list", json!({}))["bookmarks"].as_array().unwrap().clone();
    let labels: Vec<&str> = list.iter().map(|b| b["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Out", "src repo"], "sorted by name, case aside");
    assert_eq!(list[0]["kind"], "path");
    assert_eq!(list[1]["kind"], "git");
    assert_eq!(list[1]["git"]["url"], server.url());
    assert_eq!(list[1]["git"]["rev"], "dev");

    ok(&mut e, "bookmark.open", json!({"target": left, "id": id}));
    let here = location(&mut e, 0);
    assert_eq!(here["kind"], "git");
    assert_eq!(here["commit"], server.c2, "the bookmark's revision");
    let calls = server.ssh_calls().len();
    ok(&mut e, "nav.goto", json!({"target": left, "location": loc(&t.path().join("out"))}));
    ok(&mut e, "bookmark.open", json!({"target": left, "id": id}));
    assert_eq!(location(&mut e, 0), here, "the same place again");
    assert_eq!(server.ssh_calls().len(), calls, "an open mount is reused: no new connection");
    assert_eq!(ok(&mut e, "git.mounts", json!({}))["mounts"].as_array().unwrap().len(), 1);
}

/// Runs in a private mount namespace: `out/` becomes a tiny disk.
#[test]
#[ignore = "child process of the test below"]
fn full_disk_child() {
    if std::env::var_os("FC_GIT_FULL").is_none() {
        return;
    }
    let mut f = fixture("egit-full");
    mount(&mut f);
    let root = location(&mut f.e, 0);
    let at = |rel: &str| {
        let mut l = root.clone();
        l["rel"] = json!(rel);
        l
    };
    let out = f.t.path().join("out");
    let mounted = std::process::Command::new("mount").args(["-t", "tmpfs", "-o", "size=200k", "fc"]).arg(&out).status().unwrap();
    assert!(mounted.success());
    std::fs::write(out.join("big.bin"), "mine").unwrap();
    let v = run(&mut f.e, "file.copy", json!({"sources": [at("/big.bin"), at("/d")], "dest": loc(&out), "on_collision": "overwrite"}));
    assert!(v.to_string().contains("no_space"), "{v}");
    assert_eq!(std::fs::read_to_string(out.join("big.bin")).unwrap(), "mine", "never replaced by a file cut short");
    assert_eq!(std::fs::read(out.join("d/a.txt")).unwrap(), b"hello\n", "what fits is there");
    assert!(std::fs::read_dir(&out).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with('.')), "no staging left");
    let _ = std::process::Command::new("umount").arg("-l").arg(&out).status();
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "the small disk is made with unshare(1)")]
fn a_copy_out_onto_a_full_disk_publishes_whole_files_only() {
    let out = std::process::Command::new("unshare")
        .arg("-rm")
        .arg(std::env::current_exe().unwrap())
        .args(["full_disk_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env("FC_GIT_FULL", "1")
        .output()
        .expect("unshare is needed for the ENOSPC tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}
