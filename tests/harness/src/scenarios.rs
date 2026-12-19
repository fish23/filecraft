//! Keyboard scenarios shared by every interactive frontend (D-32 P8).
//!
//! Each [`Scenario`] is a fixture, a list of [`Step`]s and a check. The headless runner here
//! plays the steps through [`Frontend::handle_input`]; the GUI parity test plays the same steps
//! as real egui frames, and the TUI (FC.06b) will play them as terminal events. All runs must
//! pass the check and end in the same [`snapshot`].

use std::path::Path;
use std::time::{Duration, Instant};

use filecraft_engine::{Context, GitSetup};
use filecraft_frontend::{Frontend, Key, Mods, ScriptInput};
use serde_json::{Value, json};

/// One input step.
#[derive(Clone, Debug)]
pub enum Step {
    /// A key press with modifiers.
    Key(Mods, Key),
    /// Typed text in the panels (quick search).
    Text(&'static str),
    /// Text typed into the open dialog's field (the GUI types into its text widget).
    Field(&'static str),
    /// Presses the digit of the collision option with this id.
    Decide(&'static str),
}

pub struct Scenario {
    pub name: &'static str,
    /// Extra files on top of [`fixture`], under the root.
    pub setup: fn(&Path),
    pub steps: Vec<Step>,
    /// What must hold in the final [`snapshot`]; `root` is the fixture root (files are checked
    /// on disk).
    pub check: fn(&Path, &Value) -> Result<(), String>,
}

/// The common tree: left panel `a/` with files and a dir, right panel empty `b/`, plus the trash
/// and journal directories of the desktop context.
/// A sandbox for the review scenarios (FC.10): over `root/review/base` (`a.txt`, `old.txt`,
/// `docs/readme.md`, `keep/x.txt`), where the agent `test-client 1.2` created `new.txt` and
/// `docs/extra.md`, changed `a.txt`, deleted `old.txt`, renamed `keep` to `kept`, and made and
/// removed a scratch file. Returns the sandbox store's directory and the sandbox ID.
pub fn review_fixture(root: &Path) -> (std::path::PathBuf, String) {
    use filecraft_sandbox::{CreateOptions, DiskReserve, Store, VPath, WriteOptions};
    for (rel, body) in [("a.txt", &b"alpha"[..]), ("old.txt", b"old"), ("docs/readme.md", b"# readme"), ("keep/x.txt", b"x")] {
        let p = root.join("review/base").join(rel);
        std::fs::create_dir_all(p.parent().expect("fixture paths have a parent")).expect("fixture dir");
        std::fs::write(p, body).expect("fixture file");
    }
    let state = root.join("review/state");
    let store = Store::open(&state).expect("store").with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let base = filecraft_model::RawPath::from_bytes(root.join("review/base").as_os_str().as_encoded_bytes().to_vec());
    let mut sb = store.create(&base, &CreateOptions { quota: 256 << 20, label: Some("night-01".into()) }).expect("sandbox");
    sb.declare_agent("test-client", "1.2").expect("agent");
    let vp = |s: &str| VPath::parse(s.as_bytes()).expect("path");
    let opts = WriteOptions { replace: true, ..WriteOptions::default() };
    for (p, d) in [("new.txt", &b"new"[..]), ("docs/extra.md", b"extra"), ("scratch.tmp", b"tmp")] {
        sb.write_file(&vp(p), &mut &d[..], &opts).expect("write");
    }
    sb.remove(&vp("scratch.tmp")).expect("remove");
    sb.remove(&vp("old.txt")).expect("remove");
    sb.rename(&vp("keep"), &vp("kept")).expect("rename");
    sb.write_file(&vp("a.txt"), &mut &b"alpha changed"[..], &opts).expect("write");
    let id = sb.id().as_hex();
    sb.close().expect("close");
    (state, id)
}

pub fn fixture(root: &Path) {
    for (rel, body) in [
        ("a/alpha.txt", &b"alpha\n"[..]),
        ("a/beta.log", b"0123456789"),
        ("a/readme.md", b"Hello from FileCraft\nsecond line\n"),
        ("a/sub/inner.txt", b"x"),
    ] {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().expect("fixture paths have a parent")).expect("fixture dir");
        std::fs::write(p, body).expect("fixture file");
    }
    for d in ["b", "trash", "journal", "git/state", "git/cache"] {
        std::fs::create_dir_all(root.join(d)).expect("fixture dir");
    }
    std::fs::write(root.join("git/known_hosts"), b"").expect("known_hosts");
}

/// The fixed address of the scenario Git server (G.0R step 3): the fake `ssh` of
/// [`git_server`] serves `root/git/src` for it, so the steps can type it.
pub const GIT_URL: &str = "git@fakehost:src";

/// The Git server of the Git scenarios: `root/git/src` with `c1` on `main`, `c2` on `dev`.
pub fn git_server(root: &Path) -> filecraft_testkit::git::GitServer {
    filecraft_testkit::git::GitServer::new_in(&root.join("git"), "src")
}

/// The context every frontend of the shared scenarios runs in: the desktop with the fixture's
/// trash and journal, and Git mounts through the fake `ssh` of [`git_server`] (G.0R step 3).
pub fn context(root: &Path) -> Context {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let git = std::env::split_paths(&path).map(|d| d.join("git")).find(|p| p.is_file()).unwrap_or_else(|| "git".into());
    Context::desktop().with_trash_dir(root.join("trash")).with_journal_dir(root.join("journal")).with_git(GitSetup {
        git,
        ssh: root.join("git/bin/ssh-src"),
        known_hosts: root.join("git/known_hosts"),
        identity_agent: None,
        state_dir: root.join("git/state"),
        cache_dir: root.join("git/cache"),
        quota_bytes: 2 << 30,
    })
}

fn key(k: Key) -> Step {
    Step::Key(Mods::NONE, k)
}

fn ctrl(c: char) -> Step {
    Step::Key(Mods::CTRL, Key::Char(c))
}

fn none(_: &Path) {}

fn ensure(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what()) }
}

/// The active tab of panel `side` (0 left, 1 right) in a snapshot.
pub fn tab(v: &Value, side: usize) -> &Value {
    let p = &v["session"]["panels"][side];
    &p["tabs"][p["active_tab"].as_u64().unwrap_or(0) as usize]
}

/// The active panel's index in a snapshot.
pub fn active(v: &Value) -> usize {
    usize::from(v["session"]["active_panel"] == "right")
}

/// Name under the active panel's cursor.
pub fn cursor(v: &Value) -> String {
    tab(v, active(v))["cursor"].as_str().unwrap_or_default().to_owned()
}

/// Location of panel `side`, `<root>/…`.
pub fn location(v: &Value, side: usize) -> String {
    tab(v, side)["location"]["path"].as_str().unwrap_or_default().to_owned()
}

pub fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "Alt+Shift+Right, Alt+Z: the line moves, one panel fills the window",
            setup: none,
            steps: vec![
                Step::Key(Mods { ctrl: false, shift: true, alt: true }, Key::Right),
                Step::Key(Mods { ctrl: false, shift: true, alt: true }, Key::Right),
                Step::Key(Mods { ctrl: false, shift: true, alt: true }, Key::Left),
                Step::Key(Mods::ALT, Key::Char('z')),
                key(Key::Tab),
            ],
            check: |_, v| {
                ensure(v["split"] == json!([550, true]), || format!("split {}", v["split"]))?;
                ensure(active(v) == 1, || "Tab goes to the other panel".into())
            },
        },
        Scenario {
            // G.0R step 3b/3c: Alt+C finds a commit by its message; Alt+G lists the cache.
            name: "Alt+C picks a commit by its message, Alt+G lists the cache",
            setup: |root| drop(git_server(root)),
            steps: vec![
                ctrl('g'),
                Step::Field(GIT_URL),
                key(Key::Enter),
                Step::Key(Mods::ALT, Key::Char('c')),
                Step::Field("two"),
                key(Key::Enter),
                Step::Key(Mods::ALT, Key::Char('g')),
            ],
            check: |_, v| {
                let label = v["git"][0].as_str().unwrap_or_default();
                ensure(label.contains("dev"), || format!("the panel shows the commit \"two\" on dev: {label:?}"))?;
                ensure(v["dialog"].as_str().is_some_and(|d| d.contains("GitMounts")), || format!("Alt+G: {}", v["dialog"]))
            },
        },
        Scenario {
            name: "Ctrl+G mounts Git read-only, Ctrl+R fetches",
            setup: |root| drop(git_server(root)),
            steps: vec![ctrl('g'), Step::Field(GIT_URL), key(Key::Enter), Step::Text("d"), key(Key::Escape), key(Key::Enter), ctrl('r')],
            check: |_, v| {
                let loc = &tab(v, 0)["location"];
                ensure(loc["kind"] == "git" && loc["rel"] == "/d", || format!("the left panel in the mount's d/: {loc}"))?;
                ensure(v["dialog"] == "None", || format!("dialog {}", v["dialog"]))?;
                let label = v["git"][0].as_str().unwrap_or_default();
                ensure(label.contains("read-only") && label.contains(GIT_URL) && label.contains("main"), || format!("indicator: {label:?}"))?;
                ensure(v["git"][1].is_null(), || format!("the right panel is local: {}", v["git"][1]))?;
                ensure(v["status"].as_str().is_some_and(|s| s.contains("Fetched")), || format!("status after Ctrl+R: {}", v["status"]))
            },
        },
        Scenario {
            name: "filter dialog",
            setup: none,
            steps: vec![ctrl('f'), Step::Field("*.log"), key(Key::Down), key(Key::Enter)],
            check: |_, v| {
                let f = &tab(v, 0)["filter"];
                ensure(f["masks"] == json!(["*.log"]) && f["kind"] == "file", || format!("filter {f}"))
            },
        },
        Scenario {
            name: "cursor, enter and parent",
            setup: none,
            steps: vec![
                key(Key::Down),
                key(Key::End),
                key(Key::PageUp),
                key(Key::PageDown),
                key(Key::Home),
                Step::Text("su"),
                key(Key::Escape),
                key(Key::Enter),
                key(Key::Backspace),
            ],
            check: |_, v| {
                ensure(location(v, 0) == "<root>/a", || format!("left at {}", location(v, 0)))?;
                ensure(cursor(v) == "sub", || format!("cursor back on the directory left, at {:?}", cursor(v)))
            },
        },
        Scenario {
            name: "quick search",
            setup: none,
            steps: vec![Step::Text("re"), key(Key::Backspace), Step::Text("e"), key(Key::Escape)],
            check: |_, v| {
                ensure(v["quick"].is_null(), || format!("Esc ends quick search: {}", v["quick"]))?;
                ensure(cursor(v) == "readme.md", || format!("cursor {:?}", cursor(v)))
            },
        },
        Scenario {
            name: "selection keys",
            setup: none,
            // D-43: Ctrl+A selects all; - opens the mask dialog (F2: directories too, empty = *).
            steps: vec![
                key(Key::Down),
                key(Key::Insert),
                ctrl('a'),
                key(Key::Minus),
                key(Key::F(2)),
                key(Key::Enter),
                key(Key::Space),
                key(Key::NumpadMultiply),
            ],
            check: |_, v| {
                let n = &tab(v, 0)["selection_count"];
                ensure(n == 3, || format!("invert after selecting one of four leaves three, got {n}"))
            },
        },
        Scenario {
            name: "tabs and panels",
            setup: none,
            steps: vec![
                ctrl('t'),
                ctrl('t'),
                Step::Key(Mods::CTRL, Key::Tab),
                Step::Key(Mods::CTRL_SHIFT, Key::Tab),
                ctrl('w'),
                key(Key::Tab),
                ctrl('u'),
            ],
            check: |_, v| {
                let tabs = |s: usize| v["session"]["panels"][s]["tabs"].as_array().map_or(0, Vec::len);
                ensure(tabs(1) == 2 && tabs(0) == 1, || format!("tabs left {} right {}", tabs(0), tabs(1)))?;
                ensure(location(v, 0) == "<root>/b", || format!("panels swapped, left at {}", location(v, 0)))
            },
        },
        Scenario {
            // D-39: Alt+O opens the directory under the cursor in the other panel, Alt+I shows the
            // active panel's place there with the same cursor; the left panel stays active.
            name: "Alt+O and Alt+I",
            setup: none,
            steps: vec![
                Step::Text("su"),
                key(Key::Escape),
                Step::Key(Mods::ALT, Key::Char('o')),
                Step::Key(Mods::ALT, Key::Char('i')),
                Step::Text("al"),
                key(Key::Escape),
                Step::Key(Mods::ALT, Key::Char('o')),
            ],
            check: |_, v| {
                ensure(active(v) == 0, || "the active panel stays left".into())?;
                ensure(location(v, 0) == "<root>/a", || format!("left at {}", location(v, 0)))?;
                ensure(location(v, 1) == "<root>/a", || format!("Alt+O on a file shows the same place, right at {}", location(v, 1)))?;
                let right = tab(v, 1)["cursor"].as_str().unwrap_or_default().to_owned();
                ensure(right == "alpha.txt", || format!("the other panel's cursor follows, at {right:?}"))
            },
        },
        Scenario {
            name: "view mode and sorting",
            setup: none,
            steps: vec![Step::Key(Mods::CTRL, Key::F(1)), Step::Key(Mods::CTRL, Key::F(4)), Step::Key(Mods::CTRL, Key::F(4)), ctrl('h')],
            check: |_, v| {
                let t = tab(v, 0);
                ensure(v["view_mode"] == "[Brief, Full]", || format!("Ctrl+F1 is Brief: {}", v["view_mode"]))?;
                ensure(t["sort"]["key"] == "extension" && t["sort"]["descending"] == true, || format!("sort {}", t["sort"]))?;
                // D-41: hidden entries are shown by default, so Ctrl+H hides them.
                ensure(t["show_hidden"] == false, || "Ctrl+H hides hidden files (shown by default, D-41)".into())
            },
        },
        Scenario {
            name: "F5 copies",
            setup: none,
            steps: vec![Step::Text("al"), key(Key::Escape), key(Key::F(5)), key(Key::Enter)],
            check: |root, v| {
                ensure(root.join("b/alpha.txt").is_file(), || "b/alpha.txt copied".into())?;
                ensure(v["dialog"] == "None", || format!("dialog {}", v["dialog"]))
            },
        },
        Scenario {
            name: "collision answered by digit",
            setup: |root| std::fs::write(root.join("b/alpha.txt"), "old").expect("setup"),
            steps: vec![
                Step::Text("al"),
                key(Key::Escape),
                key(Key::F(5)),
                key(Key::Enter),
                Step::Decide("skip"),
                key(Key::F(5)),
                key(Key::Enter),
                Step::Decide("overwrite"),
            ],
            check: |root, _| {
                let body = std::fs::read_to_string(root.join("b/alpha.txt")).unwrap_or_default();
                ensure(body == "alpha\n", || format!("overwrite after skip, got {body:?}"))
            },
        },
        Scenario {
            name: "F7 mkdir and Shift+F6 rename",
            setup: none,
            steps: vec![
                key(Key::F(7)),
                Step::Field("new dir"),
                key(Key::Enter),
                Step::Text("be"),
                key(Key::Escape),
                Step::Key(Mods::SHIFT, Key::F(6)),
                Step::Field("2"),
                key(Key::Enter),
            ],
            check: |root, v| {
                ensure(root.join("a/new dir").is_dir(), || "a/new dir made".into())?;
                ensure(root.join("a/beta.log2").is_file(), || format!("beta.log renamed to beta.log2; status {}", v["status"]))
            },
        },
        Scenario {
            name: "F8 trash, Shift+F8 cancelled",
            setup: none,
            steps: vec![
                Step::Text("al"),
                key(Key::Escape),
                key(Key::F(8)),
                key(Key::Enter),
                Step::Text("be"),
                key(Key::Escape),
                Step::Key(Mods::SHIFT, Key::F(8)),
                key(Key::Escape),
            ],
            check: |root, v| {
                ensure(!root.join("a/alpha.txt").exists(), || "alpha.txt trashed".into())?;
                ensure(root.join("a/beta.log").exists(), || "Esc cancels the permanent delete".into())?;
                ensure(v["dialog"] == "None", || format!("dialog {}", v["dialog"]))
            },
        },
        Scenario {
            name: "hotlist",
            setup: none,
            steps: vec![ctrl('d'), key(Key::Char('a')), key(Key::Escape), key(Key::Tab), ctrl('d'), key(Key::Char('1'))],
            check: |_, v| {
                ensure(v["dialog"] == "None", || "opening closes the hotlist".into())?;
                ensure(location(v, 1) == "<root>/a", || format!("right panel at {}", location(v, 1)))
            },
        },
        Scenario {
            name: "viewer and Multi-Rename",
            setup: none,
            steps: vec![ctrl('m'), key(Key::Escape), Step::Text("rea"), key(Key::Escape), key(Key::Enter), key(Key::F(3))],
            check: |_, v| {
                ensure(v["multi_rename"] == false, || "Esc closes Multi-Rename".into())?;
                ensure(v["viewer"].is_null(), || "F3 closes the viewer opened by Enter".into())
            },
        },
        Scenario {
            name: "F3 views text",
            setup: none,
            steps: vec![Step::Text("rea"), key(Key::Escape), key(Key::F(3))],
            check: |_, v| ensure(v["viewer"] == json!(["Hello from FileCraft", "second line"]), || format!("viewer {}", v["viewer"])),
        },
        Scenario {
            name: "Ctrl+L goes to a directory from the history",
            setup: none,
            steps: vec![Step::Text("su"), key(Key::Escape), key(Key::Enter), ctrl('l'), key(Key::Down), key(Key::Enter)],
            check: |_, v| {
                ensure(v["dialog"] == "None", || format!("dialog {}", v["dialog"]))?;
                ensure(location(v, 0) == "<root>/a", || format!("left at {}", location(v, 0)))
            },
        },
        Scenario {
            name: "operation keys pause, background and cancel the current operation",
            setup: |root| std::fs::write(root.join("b/alpha.txt"), "old").expect("setup"),
            steps: vec![
                Step::Text("al"),
                key(Key::Escape),
                key(Key::F(5)),
                key(Key::Enter),
                ctrl('p'),
                Step::Key(Mods::CTRL_SHIFT, Key::Char('b')),
                ctrl('k'),
            ],
            check: |root, v| {
                let op = &v["operations"][0];
                ensure(op["state"] == "cancelled", || format!("Ctrl+K cancels: {op}"))?;
                ensure(op["paused"] == true && op["mode"] == "background", || format!("Ctrl+P paused, Ctrl+Shift+B sent to background: {op}"))?;
                let body = std::fs::read_to_string(root.join("b/alpha.txt")).unwrap_or_default();
                ensure(body == "old", || format!("nothing overwritten, got {body:?}"))
            },
        },
        Scenario {
            // D-39: Ctrl+B adds the active panel's place under a typed name (empty = the directory's
            // name); Ctrl+D lists bookmarks by name, `/` finds by name, F3 or D shows the detail,
            // Enter opens.
            name: "bookmarks: add, find, detail, open",
            setup: none,
            steps: vec![
                ctrl('b'),
                Step::Field("Work"),
                key(Key::Enter),
                key(Key::Tab),
                ctrl('b'),
                key(Key::Enter),
                ctrl('d'),
                Step::Text("/wo"),
                key(Key::F(3)),
                key(Key::Escape),
                key(Key::Enter),
            ],
            check: |_, v| {
                ensure(v["dialog"] == "None", || format!("Enter opens and closes the list: {}", v["dialog"]))?;
                ensure(active(v) == 1, || "the right panel was active".into())?;
                ensure(location(v, 1) == "<root>/a", || format!("\"Work\" (the left panel's place) opened on the right, at {}", location(v, 1)))
            },
        },
        Scenario {
            name: "F10 quits",
            setup: none,
            steps: vec![key(Key::F(10))],
            check: |_, v| ensure(v["quit"] == true, || "quit requested".into()),
        },
    ]
}

/// Pumps until listings, operations and the viewer are idle, or a decision waits (bounded).
pub fn settle(fe: &mut Frontend) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        fe.pump();
        fe.tick();
        let listing = fe.engine().session().panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some()));
        if !listing && !fe.busy() || fe.pending_decision().is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "frontend did not settle: {:?}", fe.operations);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Plays `steps` headless, one frame per step, settling after each.
pub fn run_headless(fe: &mut Frontend, steps: &[Step]) {
    settle(fe);
    for step in steps {
        match step {
            Step::Key(m, k) => fe.handle_input(&mut ScriptInput::key(*m, *k)),
            Step::Text(s) => fe.handle_input(&mut ScriptInput::text(s)),
            Step::Field(s) => {
                if let Some(f) = fe.dialog.as_mut().and_then(filecraft_frontend::Dialog::field_mut) {
                    f.push_str(s);
                }
            }
            // No decision pending: nothing to press (the scenario's check reports the outcome).
            Step::Decide(id) => {
                if let Some(op) = fe.pending_decision() {
                    let k = decision_key_of(&op, id);
                    fe.handle_input(&mut ScriptInput::key(Mods::NONE, k));
                }
            }
        }
        fe.tick();
        settle(fe);
    }
}

/// What a frontend shows besides pixels or cells.
pub struct Shown {
    pub dialog: String,
    pub quick: Option<String>,
    pub view_mode: String,
    pub status: Option<String>,
    pub quit: bool,
    pub multi_rename: bool,
    pub viewer: Option<Vec<String>>,
    /// State, pause and mode of each operation (`operation.list`).
    pub operations: Vec<Value>,
    /// The Git indicator of each panel (G.0R step 3).
    pub git: [Option<String>; 2],
    /// The left panel's share and whether one panel fills the window (FC-PNL-02).
    pub split: (u64, bool),
}

impl Shown {
    pub fn of(fe: &Frontend) -> Shown {
        Shown {
            dialog: format!("{:?}", fe.dialog),
            quick: fe.quick.clone(),
            view_mode: format!("{:?}", fe.view_mode),
            status: fe.status.clone(),
            quit: fe.quit_requested,
            multi_rename: fe.multi_rename.is_some(),
            viewer: fe.viewer.as_ref().map(|v| v.rows(20)),
            operations: fe.operations.iter().map(|o| json!({"state": o["state"], "paused": o["paused"], "mode": o["mode"]})).collect(),
            git: [fe.git_label(0), fe.git_label(1)],
            split: (fe.split(), fe.one_panel()),
        }
    }
}

/// The engine session (`session.inspect`, paths as `<root>/…`), what the frontend shows, and
/// the files under `root`. Two frontends that played the same steps must give equal snapshots.
pub fn snapshot(mut session: Value, shown: Shown, root: &Path) -> Value {
    // `generation` counts re-listings; how many inotify events coalesce into one depends on
    // timing, not on the frontend, so it is left out of the comparison.
    for panel in session["panels"].as_array_mut().into_iter().flatten() {
        for tab in panel["tabs"].as_array_mut().into_iter().flatten() {
            if let Some(t) = tab.as_object_mut() {
                t.remove("generation");
            }
        }
    }
    let mut files = Vec::new();
    list(root, root, &mut files);
    let v = json!({
        "session": session,
        "dialog": shown.dialog,
        "quick": shown.quick,
        "view_mode": shown.view_mode,
        "status": shown.status,
        "quit": shown.quit,
        "multi_rename": shown.multi_rename,
        "viewer": shown.viewer,
        "operations": shown.operations,
        "git": shown.git,
        "split": shown.split,
        "files": files,
    });
    serde_json::from_str(&v.to_string().replace(&root.display().to_string(), "<root>")).expect("snapshot stays JSON")
}

/// [`snapshot`] of a headless frontend.
pub fn headless_snapshot(fe: &mut Frontend, root: &Path) -> Value {
    let session = fe.cmd("session.inspect", json!({})).unwrap_or_else(|e| json!({"error": e.message}));
    snapshot(session, Shown::of(fe), root)
}

/// The digit key that picks collision option `id` of a pending decision (an `operation.list` entry).
pub fn decision_key_of(op: &Value, id: &str) -> Key {
    let options = op["decision"]["options"].as_array().cloned().unwrap_or_default();
    let i = options.iter().position(|o| o["id"] == id).unwrap_or_else(|| panic!("option {id:?} not offered: {options:?}"));
    Key::Char(char::from(b'1' + u8::try_from(i).expect("at most nine options")))
}

fn list(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut names: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
    names.sort();
    for p in names {
        let rel = p.strip_prefix(root).map(|r| r.display().to_string()).unwrap_or_default();
        // The trash and the journal name their entries by time and process: not comparable.
        // The Git server and cache hold logs and times of their own (G.0R step 3).
        if rel.starts_with("trash/") || rel.starts_with("journal/") || rel == "git" || rel.starts_with("git/") {
            continue;
        }
        out.push(rel);
        if p.is_dir() {
            list(root, &p, out);
        }
    }
}
