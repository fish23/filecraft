//! FC-DOC-01 (§5a.1, D-19): `docs/AGENT_SANDBOX.md` is a tested document. Every code block
//! tagged `doctest=NAME` is taken out of the Markdown and run against the real binaries
//! (`filecraft-mcp`, `filecraft-cli`) in a hermetic environment, in the order a reader follows
//! them: start the server, the MCP client configuration, the agent's calls, resuming the sandbox,
//! the owner's review, commit (on a terminal) and clean-up. `<id>` stands for the sandbox ID and
//! `/path/to/Workspace` for the directory the reader chooses; the test fills in the real ones.
//! The prominent warning (isolation holds only while FileCraft is the agent's only file tool)
//! must stand before the first code block.
#![cfg(target_os = "linux")]

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{BIN, Mcp};
use filecraft_testkit::TempDir;
use serde_json::Value;

const DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/AGENT_SANDBOX.md");
const REQUIRED: [&str; 8] = ["start", "config", "agent-calls", "resume", "review", "commit", "discard", "remove"];

fn doc() -> String {
    std::fs::read_to_string(DOC).unwrap_or_else(|e| panic!("FC-DOC-01: {DOC} must exist: {e}"))
}

/// The `doctest=NAME` blocks of the document, and the text before the first code block.
fn blocks(md: &str) -> (BTreeMap<String, String>, String) {
    let mut found = BTreeMap::new();
    let mut intro = String::new();
    let mut open: Option<(Option<String>, String)> = None;
    let mut seen_code = false;
    for line in md.lines() {
        match (&mut open, line.trim_start().strip_prefix("```")) {
            (None, Some(info)) => {
                seen_code = true;
                let name = info.split_whitespace().find_map(|t| t.strip_prefix("doctest=")).map(str::to_owned);
                open = Some((name, String::new()));
            }
            (Some(_), Some(_)) => {
                let (name, body) = open.take().unwrap();
                if let Some(n) = name {
                    assert!(found.insert(n.clone(), body).is_none(), "doctest block {n:?} appears twice");
                }
            }
            (Some((_, body)), None) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, None) => {
                if !seen_code {
                    intro.push_str(line);
                    intro.push('\n');
                }
            }
        }
    }
    assert!(open.is_none(), "an unclosed code block");
    (found, intro)
}

struct Fx {
    t: TempDir,
    home: PathBuf,
    bin: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let t = TempDir::new("doc");
        let home = t.dir("home");
        // The documents call `filecraft-mcp` and `filecraft-cli` by name, as an installed user does.
        let bin = t.dir("bin");
        let cli = Path::new(BIN).with_file_name("filecraft-cli");
        assert!(cli.exists(), "BLOCKED: {} is built by `cargo test --workspace`", cli.display());
        std::os::unix::fs::symlink(BIN, bin.join("filecraft-mcp")).unwrap();
        std::os::unix::fs::symlink(&cli, bin.join("filecraft-cli")).unwrap();
        Fx { t, home, bin }
    }

    /// A workspace with a few files, as the reader's `Workspace` directory.
    fn workspace(&self, name: &str) -> PathBuf {
        self.t.file(format!("{name}/a.txt"), b"alpha");
        self.t.file(format!("{name}/docs/readme.md"), b"# readme");
        self.t.path().join(name)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }

    /// The hermetic environment with `bin` first on PATH.
    fn shell(&self, program: &str, args: &[&str]) -> Command {
        let mut c = Command::new(program);
        c.args(args)
            .env("HOME", &self.home)
            .env("XDG_STATE_HOME", self.home.join("state"))
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_CACHE_HOME", self.home.join("cache"))
            .env("XDG_DATA_HOME", self.home.join("data"))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .current_dir(self.t.path());
        let path = format!("{}:{}", self.bin.display(), std::env::var("PATH").unwrap_or_default());
        c.env("PATH", path);
        c
    }

    fn bash(&self, script: &str) -> (Option<i32>, String, String) {
        let o = self.shell("bash", &["-ec", script]).stdin(Stdio::null()).output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    /// The command line on a terminal (`script(1)`), the answer typed after the prompt appears.
    fn tty(&self, line: &str, answer: &str) -> (Option<i32>, String) {
        let mut child = self
            .shell("script", &["-qec", line, "/dev/null"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("BLOCKED: script(1) is needed for a terminal");
        let mut stdin = child.stdin.take().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        stdin.write_all(format!("{answer}\n").as_bytes()).unwrap();
        drop(stdin);
        let o = child.wait_with_output().unwrap();
        (o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }
}

/// The first non-empty, non-comment line of a block split into words.
fn words(block: &str) -> Vec<String> {
    let line = block.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).expect("a command line");
    line.split_whitespace().map(str::to_owned).collect()
}

fn fill(block: &str, id: &str, workspace: &Path) -> String {
    block.replace("<id>", id).replace("/path/to/Workspace", &workspace.display().to_string())
}

fn sandbox_id(mcp: &mut Mcp) -> String {
    let r = mcp.call("inspect_state", serde_json::json!({}));
    let env = &r["structuredContent"];
    assert_eq!(env["status"], "ok", "{r}");
    env["data"]["sandbox"]["id"].as_str().unwrap_or_else(|| panic!("inspect_state names the sandbox: {r}")).to_owned()
}

#[test]
fn the_document_has_the_warning_and_every_tested_block() {
    let md = doc();
    let (found, intro) = blocks(&md);
    for name in REQUIRED {
        assert!(found.contains_key(name), "docs/AGENT_SANDBOX.md needs a `doctest={name}` block");
    }
    let warning: String = intro.lines().filter(|l| l.starts_with('>')).collect::<Vec<_>>().join(" ");
    assert!(warning.contains("jediný souborový nástroj"), "the warning stands in a quote before the first code block: {intro}");
    assert!(warning.to_lowercase().contains("izolace"), "{warning}");
    assert!(md.contains("filecraft --review"), "the way back to the human (FC-SB-12)");
}

#[test]
fn the_commands_of_the_guide_work_in_the_order_of_the_guide() {
    let md = doc();
    let (b, _) = blocks(&md);
    let fx = Fx::new();
    let ws = fx.workspace("Workspace");
    let before = Fx::names(&ws);

    // 1. Start: the documented command line starts a server bound to a new sandbox.
    let w = words(&fill(&b["start"], "<id>", &ws));
    assert_eq!(w[0], "filecraft-mcp", "{w:?}");
    let args: Vec<&str> = w[1..].iter().map(String::as_str).collect();
    assert!(args.contains(&"--sandbox"), "{args:?}");
    let mut mcp = Mcp::spawn(&fx.home, fx.t.path(), &args);
    let discover = mcp.result("server/discover", serde_json::json!({}));
    assert!(discover["supportedVersions"].is_array() || discover.get("serverInfo").is_some() || discover.get("_meta").is_some(), "{discover}");
    let id = sandbox_id(&mut mcp);

    // 2. The agent's calls, exactly as an MCP client sends them (`tools/call` params, one per line).
    for line in fill(&b["agent-calls"], &id, &ws).lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let call: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("agent-calls line is not JSON ({e}): {line}"));
        let r = mcp.call(call["name"].as_str().expect("name"), call["arguments"].clone());
        assert_ne!(r["isError"], true, "{line}\n{r}");
    }
    let (code, _, err) = mcp.finish();
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(Fx::names(&ws), before, "copy-on-write: the original is untouched until the owner commits");

    // 3. Resume the same sandbox.
    let w = words(&fill(&b["resume"], &id, &ws));
    assert_eq!(w[0], "filecraft-mcp", "{w:?}");
    let args: Vec<&str> = w[1..].iter().map(String::as_str).collect();
    let mut again = Mcp::spawn(&fx.home, fx.t.path(), &args);
    assert_eq!(sandbox_id(&mut again), id, "`--sandbox-open <id>` continues the same sandbox");
    let (code, _, err) = again.finish();
    assert_eq!(code, Some(0), "{err}");

    // 4. The MCP client configuration: valid JSON whose command and arguments really start a server.
    let cfg: Value = serde_json::from_str(&fill(&b["config"], &id, &fx.workspace("Configured"))).expect("the configuration is JSON");
    let servers = cfg["mcpServers"].as_object().expect("`mcpServers`");
    assert!(!servers.is_empty());
    for (name, s) in servers {
        assert_eq!(s["command"], "filecraft-mcp", "{name}");
        let args: Vec<String> = s["args"].as_array().expect("args").iter().map(|a| a.as_str().unwrap().to_owned()).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut m = Mcp::spawn(&fx.home, fx.t.path(), &args);
        assert!(!sandbox_id(&mut m).is_empty(), "{name}");
        let (code, _, err) = m.finish();
        assert_eq!(code, Some(0), "{name}: {err}");
    }

    // 5. Review as the owner (no terminal needed): read-only commands.
    let (code, out, err) = fx.bash(&fill(&b["review"], &id, &ws));
    assert_eq!(code, Some(0), "{out}\n{err}");
    assert!(out.contains(&id), "{out}");
    assert!(out.contains("created"), "the diff shows what the agent made: {out}");

    // 6. Commit on a terminal: the ID is typed back; only then the original changes.
    let line = words(&fill(&b["commit"], &id, &ws)).join(" ");
    let (code, out) = fx.tty(&line, &id);
    assert_eq!(code, Some(0), "{out}");
    assert_ne!(Fx::names(&ws), before, "the commit applied the agent's work to the original");

    // 7. Clean-up: `remove` after the commit; `discard` on the sandbox of the configuration example.
    let (code, out) = fx.tty(&words(&fill(&b["remove"], &id, &ws)).join(" "), &id);
    assert_eq!(code, Some(0), "{out}");
    let (code, out, _) = fx.bash("filecraft-cli sandbox list");
    assert_eq!(code, Some(0));
    let listed: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    let other = listed["data"]["sandboxes"].as_array().unwrap().first().expect("the configured sandbox").clone();
    let oid = other["id"].as_str().unwrap().to_owned();
    let (code, out) = fx.tty(&words(&fill(&b["discard"], &oid, &ws)).join(" "), &oid);
    assert_eq!(code, Some(0), "{out}");
}
