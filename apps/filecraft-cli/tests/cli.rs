//! FC.09 step 1 (FC-CLI-01, §11.2, §5a.4, §5a.8, ADDON FC-AP-01): the real `filecraft-cli`
//! binary. One JSON response per line on stdout, diagnostics on stderr, documented exit codes
//! (0 ok, 1 operational failure, 2 usage/schema, 3 policy, 4 partial/cancelled/recovery), an
//! ordered script that stops at the first error unless `--continue`, the access gate before
//! anything starts, the agent role with `--sandbox-open` and the owner's sandbox commands with a
//! confirmation on a terminal.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use filecraft_model::RawPath;
use filecraft_sandbox::{CreateOptions, Store, VPath, WriteOptions};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_filecraft-cli");

struct Fx {
    t: TempDir,
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        t.dir("home");
        Fx { t }
    }

    fn home(&self) -> PathBuf {
        self.t.path().join("home")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        self.command(BIN, args)
    }

    /// `program` with this fixture's hermetic environment (XDG directories under `home`).
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let home = self.home();
        let mut c = Command::new(program);
        c.args(args)
            .env("HOME", &home)
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .current_dir(self.t.path())
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Out {
        Out::from(self.cmd(args).output().expect("run filecraft-cli"))
    }

    fn run_stdin(&self, args: &[&str], input: &str) -> Out {
        let mut child = self.cmd(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).ok(); // the process may already have exited without reading (BrokenPipe)
        Out::from(child.wait_with_output().unwrap())
    }

    fn store(&self) -> Store {
        Store::open(&self.home().join("state/filecraft/sandboxes")).unwrap()
    }
}

struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl From<Output> for Out {
    fn from(o: Output) -> Out {
        Out {
            code: o.status.code(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }
}

impl Out {
    /// Every stdout line is one JSON response envelope (nothing else on stdout).
    fn lines(&self) -> Vec<Value> {
        self.stdout
            .lines()
            .map(|l| {
                let v: Value = serde_json::from_str(l).unwrap_or_else(|_| panic!("stdout line is not JSON: {l:?}\nstderr: {}", self.stderr));
                assert_eq!(v["schema"], 1, "{l}");
                assert!(["ok", "error"].contains(&v["status"].as_str().unwrap_or("")), "{l}");
                v
            })
            .collect()
    }

    fn only(&self) -> Value {
        let l = self.lines();
        assert_eq!(l.len(), 1, "one response expected: {}\nstderr: {}", self.stdout, self.stderr);
        l.into_iter().next().unwrap()
    }

    fn expect(&self, code: i32) -> &Out {
        assert_eq!(self.code, Some(code), "exit code\nstdout: {}\nstderr: {}", self.stdout, self.stderr);
        self
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn local(p: &Path) -> Value {
    json!({"kind": "local", "path": s(p)})
}

fn cmd(id: &str, params: Value) -> String {
    format!("{id}={params}")
}

fn err_code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

#[test]
fn list_commands_prints_the_catalog_as_one_response() {
    let fx = Fx::new("cli-list");
    let out = fx.run(&["list-commands"]);
    out.expect(0);
    let v = out.only();
    assert_eq!(v["status"], "ok");
    let cmds = v["data"]["commands"].as_array().expect("commands");
    let find = |id: &str| cmds.iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("{id} listed"));
    assert!(find("file.copy")["params"].as_array().is_some_and(|p| !p.is_empty()), "schema of every implemented command");
    assert_eq!(find("file.copy")["available"], true);
    assert_eq!(find("file.open")["available"], false, "no launching from the CLI (FC-OPEN-05)");
    assert_eq!(find("panel.resize")["available"], false, "UI-only commands are listed but unavailable headless");
    assert!(out.stderr.is_empty(), "nothing on stderr for a clean run: {}", out.stderr);
}

#[test]
fn run_executes_commands_in_order_one_line_each() {
    let fx = Fx::new("cli-run");
    let data = fx.t.dir("data");
    fx.t.file("data/b.txt", b"b");
    fx.t.file("data/a.txt", b"a");
    let out = fx.run(&[
        "run",
        "--cmd",
        &cmd("nav.goto", json!({"target": {"panel": "left"}, "location": local(&data)})),
        "--cmd",
        &cmd("file.mkdir", json!({"parent": local(&data), "name": "made"})),
        "--cmd",
        "nav.list",
    ]);
    out.expect(0);
    let lines = out.lines();
    assert_eq!(lines.len(), 3, "{}", out.stdout);
    assert!(lines.iter().all(|l| l["status"] == "ok"), "{}", out.stdout);
    assert_eq!(lines.iter().map(|l| l["request_id"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["cli-1", "cli-2", "cli-3"]);
    let names: Vec<&str> = lines[2]["data"]["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["made", "a.txt", "b.txt"], "listing after mkdir, natural order, dirs first, no `..` row");
    assert!(data.join("made").is_dir());
}

#[test]
fn exit_codes_follow_the_documented_classes() {
    let fx = Fx::new("cli-exit");
    let data = fx.t.dir("data");
    fx.t.file("data/x.txt", b"new");
    fx.t.file("dest/x.txt", b"old");
    let dest = fx.t.path().join("dest");
    // 2: usage and schema.
    for args in [
        vec!["bogus"],
        vec![],
        vec!["run"],
        vec!["run", "--cmd", "nav.goto={not json"],
        vec!["run", "--cmd", "no.such.command"],
        vec!["run", "--cmd", "nav.goto={\"locaton\":{}}"],
        vec!["run", "--cmd", "panel.resize"],
    ] {
        let out = fx.run(&args);
        assert_eq!(out.code, Some(2), "{args:?}\nstdout: {}\nstderr: {}", out.stdout, out.stderr);
    }
    let out = fx.run(&["run", "--cmd", "no.such.command"]);
    assert_eq!(err_code(&out.only()), "unknown_command");
    // 1: operational failure.
    let out = fx.run(&["run", "--cmd", &cmd("nav.goto", json!({"location": local(&fx.t.path().join("missing"))}))]);
    out.expect(1);
    assert_eq!(err_code(&out.only()), "not_found");
    // 3: policy.
    let out = fx.run(&["run", "--cmd", &cmd("file.open", json!({"location": local(&data.join("x.txt"))}))]);
    out.expect(3);
    assert_eq!(err_code(&out.only()), "policy_denied");
    // A collision nobody answers fails the item (non-interactive, no implicit overwrite): 1;
    // with another item copied the run is partial: 4.
    let copy = json!({"sources": [local(&data.join("x.txt"))], "dest": local(&dest)});
    let out = fx.run(&["run", "--cmd", &cmd("file.copy", copy.clone())]);
    out.expect(1);
    assert_eq!(out.only()["data"]["failed"][0]["error"]["code"], "already_exists");
    fx.t.file("data/y.txt", b"y");
    let two = json!({"sources": [local(&data.join("x.txt")), local(&data.join("y.txt"))], "dest": local(&dest)});
    let out = fx.run(&["run", "--cmd", &cmd("file.copy", two)]);
    out.expect(4);
    assert_eq!(out.only()["data"]["state"], "partial");
    assert_eq!(std::fs::read(dest.join("x.txt")).unwrap(), b"old");
    // and with an explicit policy it completes (FC-FS-02, `--on-collision` = the parameter).
    let mut copy = copy;
    copy["on_collision"] = json!("overwrite_all");
    fx.run(&["run", "--cmd", &cmd("file.copy", copy)]).expect(0);
    assert_eq!(std::fs::read(dest.join("x.txt")).unwrap(), b"new");
    // --help and --version are not errors.
    let out = fx.run(&["--help"]);
    out.expect(0);
    assert!(out.stdout.contains("usage: filecraft-cli"), "{}", out.stdout);
    fx.run(&["--version"]).expect(0);
}

#[test]
fn script_is_ordered_and_stops_at_the_first_error_unless_continue() {
    let fx = Fx::new("cli-script");
    let data = fx.t.dir("data");
    let script = json!([
        {"command": "file.mkdir", "params": {"parent": local(&data), "name": "one"}},
        {"command": "nav.goto", "params": {"location": local(&data.join("missing"))}, "request_id": "mine"},
        {"command": "file.mkdir", "params": {"parent": local(&data), "name": "three"}},
    ]);
    let file = fx.t.file("job.json", script.to_string().as_bytes());
    let out = fx.run(&["run", "--script", s(&file)]);
    out.expect(1);
    let lines = out.lines();
    assert_eq!(lines.len(), 2, "stops after the failing command: {}", out.stdout);
    assert_eq!(lines[1]["request_id"], "mine", "a script may name its requests");
    assert!(data.join("one").is_dir() && !data.join("three").exists(), "no implied rollback, nothing after the error");
    std::fs::remove_dir(data.join("one")).unwrap();
    let out = fx.run(&["run", "--continue", "--script", s(&file)]);
    out.expect(1);
    assert_eq!(out.lines().len(), 3, "--continue runs everything and reports the first failure: {}", out.stdout);
    assert!(data.join("three").is_dir());
    // JSON Lines from stdin.
    let jsonl = format!(
        "{}\n\n{}\n",
        json!({"command": "file.mkdir", "params": {"parent": local(&data), "name": "four"}}),
        json!({"command": "nav.goto", "params": {"location": local(&data)}})
    );
    let out = fx.run_stdin(&["run", "--script", "-"], &jsonl);
    out.expect(0);
    assert_eq!(out.lines().len(), 2);
    assert!(data.join("four").is_dir());
}

#[test]
fn malformed_or_oversized_scripts_run_nothing() {
    let fx = Fx::new("cli-script-bad");
    let data = fx.t.dir("data");
    let first = json!({"command": "file.mkdir", "params": {"parent": local(&data), "name": "never"}}).to_string();
    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    for bad in [
        format!("{first}\n{{not json\n"),
        format!("{first}\n{{\"command\": 5}}\n"),
        format!("{first}\n{{\"command\": \"nav.list\", \"extra\": 1}}\n"),
        format!("{first}\n{deep}\n"),
        format!("{first}\n{{\"command\": \"nav.list\", \"params\": \"x\"}}\n"),
        "{\"command\": \"nav.list\"}\n".repeat(10_001),
        format!("{{\"command\": \"file.write\", \"params\": {{\"text\": \"{}\"}}}}\n", "x".repeat(2 << 20)),
    ] {
        let out = fx.run_stdin(&["run", "--script", "-"], &bad);
        assert_eq!(out.code, Some(2), "{}\nstderr: {}", &bad[..bad.len().min(120)], out.stderr);
        assert!(!data.join("never").exists(), "the whole script is checked before the first command runs");
        assert!(out.stdout.is_empty(), "no responses for a rejected script: {}", out.stdout);
        assert!(!out.stderr.is_empty(), "a diagnostic on stderr");
    }
}

#[test]
fn access_gate_runs_before_anything_and_restricted_runs_stay_virtual() {
    let fx = Fx::new("cli-access");
    let root = fx.t.dir("Canary-Root-7f3a");
    fx.t.file("Canary-Root-7f3a/in/a.txt", b"a");
    fx.t.dir("Canary-Root-7f3a/secret");
    // Bad configurations: exit 2, invalid_params, nothing created (ADDON FC-AP-01).
    for args in [vec!["--read-root", "./in", "list-commands"], vec!["--root", s(&root), "--root", s(&root), "inspect"], vec!["--root", "", "inspect"]]
    {
        let out = fx.run(&args);
        assert_eq!(out.code, Some(2), "{args:?}: {}", out.stderr);
        assert!(out.stderr.contains("invalid_params"), "{}", out.stderr);
        assert!(out.stdout.is_empty());
        assert_eq!(std::fs::read_dir(fx.home()).unwrap().count(), 0, "nothing initialised");
    }
    let base = ["--root", s(&root), "--read-root", "./in", "--write-root", "./out"];
    let run = |cmds: &[String]| {
        let mut a: Vec<&str> = base.to_vec();
        a.push("run");
        for c in cmds {
            a.push("--cmd");
            a.push(c);
        }
        fx.run(&a)
    };
    let out = run(&[cmd("nav.goto", json!({"location": {"kind": "local", "path": "/in"}})), "nav.list".into()]);
    out.expect(0);
    assert!(out.stderr.contains("warning") && out.stderr.contains("./out"), "pending grant warning on stderr: {}", out.stderr);
    let l = out.lines();
    assert_eq!(l[1]["data"]["entries"][0]["name"], "a.txt");
    // Policy: writing where only reading is allowed, reading outside the grants.
    let out = run(&[cmd("file.mkdir", json!({"parent": {"kind": "local", "path": "/in"}, "name": "x"}))]);
    out.expect(3);
    let out = run(&[cmd("nav.goto", json!({"location": {"kind": "local", "path": "/secret"}}))]);
    out.expect(3);
    // A pending write grant materialises on the first write into it (decision 7).
    let out = run(&[cmd("file.mkdir", json!({"parent": {"kind": "local", "path": "/out"}, "name": "made"}))]);
    out.expect(0);
    assert!(root.join("out/made").is_dir());
    // `..` cannot leave the root.
    let out = run(&[cmd("nav.goto", json!({"location": {"kind": "local", "path": "/in/../../"}}))]);
    assert!(matches!(out.code, Some(2 | 3)), "{}", out.stdout);
    // Paths on the wire are virtual: the host root never appears on stdout.
    let out = run(&["session.inspect".into(), cmd("nav.goto", json!({"location": {"kind": "local", "path": "/in"}})), "session.inspect".into()]);
    assert!(!out.stdout.contains("Canary-Root-7f3a"), "host root leaked: {}", out.stdout);
}

#[test]
fn inspect_shows_the_session_and_its_access_policy() {
    let fx = Fx::new("cli-inspect");
    let root = fx.t.dir("root");
    fx.t.dir("root/in");
    let out = fx.run(&["inspect"]);
    out.expect(0);
    let v = out.only();
    assert!(v["data"]["panels"].is_array(), "{v}");
    assert_eq!(v["data"]["access"], Value::Null, "standard mode: no access policy");
    let out = fx.run(&["--root", s(&root), "--read-root", "./in", "inspect"]);
    out.expect(0);
    let a = &out.only()["data"]["access"];
    assert_eq!(a["read"]["paths"][0]["path"], "/in", "{a}");
    assert_eq!(a["write"]["mode"], "none");
    assert_eq!(a["launch"], "local", "the CLI is a local, human launch (ADDON table)");
    assert_eq!(a["root"], "/", "JSON paths are virtual; the real root is the desktop indicator's detail (ADDON §5)");
}

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

/// A sandbox over `base` with `new.txt` written in it, as an agent left it.
fn agent_sandbox(fx: &Fx, base: &Path) -> String {
    let mut sb = fx.store().create(&raw(base), &CreateOptions { quota: 64 << 20, label: Some("night-01".into()) }).unwrap();
    sb.write_file(&VPath::parse(b"new.txt").unwrap(), &mut &b"from agent"[..], &WriteOptions::default()).unwrap();
    let id = sb.id().as_hex();
    sb.close().unwrap();
    id
}

#[test]
fn sandbox_open_is_the_agent_role() {
    let fx = Fx::new("cli-agent");
    let base = fx.t.dir("base");
    fx.t.file("base/a.txt", b"alpha");
    let id = agent_sandbox(&fx, &base);
    let sb = |rel: &str| json!({"kind": "sandbox", "id": id, "rel": rel});
    let out = fx.run(&[
        "--sandbox-open",
        &id,
        "run",
        "--cmd",
        &cmd("file.write", json!({"location": sb("cli.txt"), "text": "from cli"})),
        "--cmd",
        "nav.list",
        "--cmd",
        "sandbox.inspect",
    ]);
    out.expect(0);
    let l = out.lines();
    let names: Vec<&str> = l[1]["data"]["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a.txt", "cli.txt", "new.txt"], "the panels start at the sandbox root (merged view)");
    assert_eq!(l[2]["data"]["id"], id.as_str());
    assert!(!base.join("cli.txt").exists(), "copy-on-write: the base is untouched");
    // The agent never reaches the host, never launches, never commits itself.
    for (c, code) in [
        (cmd("nav.goto", json!({"location": local(&base)})), "policy_denied"),
        (cmd("file.open", json!({"location": sb("a.txt")})), "policy_denied"),
        (cmd("sandbox.commit", json!({"id": id, "generation": 1, "confirm": id})), "policy_denied"),
        (cmd("sandbox.discard", json!({"id": id, "confirm": id})), "policy_denied"),
    ] {
        let out = fx.run(&["--sandbox-open", &id, "run", "--cmd", &c]);
        out.expect(3);
        assert_eq!(err_code(&out.only()), code, "{c}");
    }
    // Owner subcommands are not for the agent role.
    let out = fx.run(&["--sandbox-open", &id, "sandbox", "list"]);
    out.expect(2);
    // The one writer (§5a.3): a second writer while the first runs is `busy` (exit 1).
    let held = fx.store().open_sandbox(filecraft_model::SandboxId::parse(&id).unwrap(), filecraft_sandbox::Mode::Write).unwrap();
    let out = fx.run(&["--sandbox-open", &id, "inspect"]);
    out.expect(1);
    assert!(out.stderr.contains("busy"), "{}", out.stderr);
    drop(held);
    // --sandbox DIR belongs to GUI and MCP (§5a.8); bad IDs are usage errors.
    fx.run(&["--sandbox", s(&base), "inspect"]).expect(2);
    fx.run(&["--sandbox-open", "XYZ", "inspect"]).expect(2);
}

#[test]
fn owner_sandbox_commands_need_a_confirmation_on_a_terminal() {
    let fx = Fx::new("cli-owner");
    let base = fx.t.dir("base");
    fx.t.file("base/a.txt", b"alpha");
    let id = agent_sandbox(&fx, &base);
    let out = fx.run(&["sandbox", "list"]);
    out.expect(0);
    let list = out.only();
    let mine = list["data"]["sandboxes"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).cloned().expect("listed");
    assert_eq!(mine["label"], "night-01");
    let out = fx.run(&["sandbox", "inspect", &id]);
    out.expect(0);
    assert_eq!(out.only()["data"]["id"], id.as_str());
    let out = fx.run(&["sandbox", "diff", &id]);
    out.expect(0);
    let d = out.only();
    assert_eq!(d["data"]["items"][0]["kind"], "created", "{d}");
    fx.run(&["sandbox", "journal", &id]).expect(0);
    let out = fx.run(&["sandbox", "validate", &id]);
    out.expect(0);
    // Without a terminal: refused, nothing changed (§5a.4: confirmation on a TTY).
    for action in ["commit", "discard", "remove"] {
        let out = fx.run(&["sandbox", action, &id]);
        out.expect(3);
        assert_eq!(err_code(&out.only()), "policy_denied", "{action}");
        assert!(out.stderr.contains("terminal"), "{}", out.stderr);
    }
    let out = fx.run_stdin(&["sandbox", "commit", &id], &format!("{id}\n"));
    out.expect(3);
    assert!(!base.join("new.txt").exists());
    // On a terminal: a wrong answer cancels, the ID commits.
    let tty = |action: &str, answer: &str| -> Out {
        let line = format!("{BIN} sandbox {action} {id}");
        let mut child = fx
            .command("script", &["-qec", &line, "/dev/null"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("BLOCKED: script(1) is needed for a terminal");
        let mut stdin = child.stdin.take().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        stdin.write_all(format!("{answer}\n").as_bytes()).unwrap();
        drop(stdin);
        Out::from(child.wait_with_output().unwrap())
    };
    let out = tty("commit", "nope");
    assert_eq!(out.code, Some(4), "a refused confirmation cancels: {}\n{}", out.stdout, out.stderr);
    assert!(!base.join("new.txt").exists());
    let out = tty("commit", &id);
    assert_eq!(out.code, Some(0), "{}\n{}", out.stdout, out.stderr);
    assert!(out.stdout.contains("created"), "the summary shows what will change: {}", out.stdout);
    assert_eq!(std::fs::read(base.join("new.txt")).unwrap(), b"from agent");
    let out = tty("remove", &id);
    assert_eq!(out.code, Some(0), "{}\n{}", out.stdout, out.stderr);
    let out = fx.run(&["sandbox", "inspect", &id]);
    out.expect(1);
    assert_eq!(err_code(&out.only()), "not_found");
}
