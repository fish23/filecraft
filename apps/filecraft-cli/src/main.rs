//! FileCraft CLI (FC-CLI-01, §11.2, D-17): a non-interactive headless session over the same
//! command catalog as the GUI, TUI and MCP.
//!
//! stdout carries one JSON response envelope per line and nothing else; diagnostics, warnings and
//! the owner's confirmation dialogue go to stderr. Exit codes: 0 success, 1 operational failure,
//! 2 usage or schema, 3 policy denial, 4 partial, cancelled or recovery required.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use filecraft_engine::access::{AccessPolicy, LaunchKind};
use filecraft_engine::launch::{self, SandboxArg};
use filecraft_engine::{Context, Engine};
use filecraft_model::{ErrorCode, FcError, Limits, SandboxId};
use serde_json::{Map, Value, json};

const USAGE: &str = "usage: filecraft-cli [ACCESS] [--sandbox-open ID] COMMAND
commands:
  list-commands                  the command catalog with parameters and availability
  inspect                        the session: panels, access policy, sandbox
  run [--continue] (--cmd ID[=PARAMS_JSON])...
  run [--continue] --script FILE|-
                                 commands in order, one response per line; a script is a JSON
                                 array or JSON Lines of {\"command\", \"params\"?, \"request_id\"?};
                                 the first error stops the run unless --continue
  sandbox list
  sandbox inspect|diff|journal|validate ID [--filter all|changes] [--offset N] [--limit N]
  sandbox commit|discard|remove ID
                                 owner only; asks on the terminal for the ID as confirmation

restricted session (ADDON Access Policy):
  --root DIR  --read-root PATH...  --write-root PATH...  --restrictive-root[=BOOL]
  JSON paths are virtual inside DIR (`/` = DIR).

sandbox agent (SandboxFS): --sandbox-open ID
  the session sees only the sandbox; changes stay in its overlay; no owner commands.

exit codes: 0 ok, 1 operational failure, 2 usage or schema, 3 policy denied,
            4 partial, cancelled or recovery required
  --help, --version";

/// Bounds of one run (FC-SEC-05): checked before the first command runs.
const MAX_SCRIPT_BYTES: usize = 64 << 20;
const MAX_COMMANDS: usize = 10_000;

/// A usage error: exit 2 with a diagnostic, nothing started.
struct Usage(String);

impl From<String> for Usage {
    fn from(s: String) -> Usage {
        Usage(s)
    }
}

impl From<&str> for Usage {
    fn from(s: &str) -> Usage {
        Usage(s.to_owned())
    }
}

#[derive(Debug, PartialEq)]
enum Owner {
    Commit,
    Discard,
    Remove,
}

#[derive(Debug)]
enum Action {
    Help,
    Version,
    /// Commands checked and ready, as request JSON, and whether to go on after an error.
    Run {
        requests: Vec<String>,
        keep_going: bool,
    },
    /// An owner action that needs a confirmation on the terminal.
    Confirm {
        action: Owner,
        id: String,
    },
}

/// One request envelope as the engine reads it.
fn request(id: &str, command: &str, params: Value) -> String {
    json!({"schema": 1, "request_id": id, "command": command, "params": params}).to_string()
}

/// `ID` or `ID=PARAMS_JSON`.
fn parse_cmd(spec: &str, n: usize, limits: &Limits) -> Result<String, Usage> {
    let (command, params) = match spec.split_once('=') {
        Some((c, p)) => {
            if filecraft_model::json_depth_exceeds(p, limits.max_json_depth) {
                return Err(format!("--cmd {c}: parameters nested too deeply").into());
            }
            let v: Value = serde_json::from_str(p).map_err(|e| format!("--cmd {c}: parameters are not valid JSON: {e}"))?;
            if !v.is_object() {
                return Err(format!("--cmd {c}: parameters must be a JSON object").into());
            }
            (c, v)
        }
        None => (spec, json!({})),
    };
    let req = request(&format!("cli-{n}"), command, params);
    check(&req, limits).map_err(|e| Usage(format!("--cmd {command}: {}", e.message)))?;
    Ok(req)
}

/// The envelope checks (size, depth, fields) the engine will apply, done up front.
fn check(req: &str, limits: &Limits) -> Result<(), FcError> {
    filecraft_model::CommandEnvelope::parse(req, limits).map(|_| ())
}

/// One script item: `{"command", "params"?, "request_id"?, "schema"?}`.
fn script_item(v: &Value, n: usize, limits: &Limits) -> Result<String, String> {
    let obj = v.as_object().ok_or("not an object")?;
    if let Some(k) = obj.keys().find(|k| !["command", "params", "request_id", "schema"].contains(&k.as_str())) {
        return Err(format!("unexpected field {k}"));
    }
    if obj.get("schema").is_some_and(|s| s != 1) {
        return Err("unsupported schema".into());
    }
    let command = obj.get("command").and_then(Value::as_str).ok_or("missing or invalid command")?;
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    let id = match obj.get("request_id") {
        None => format!("cli-{n}"),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err("request_id must be a string".into()),
    };
    let req = request(&id, command, params);
    check(&req, limits).map_err(|e| e.message)?;
    Ok(req)
}

/// A whole script: a JSON array, or JSON Lines (blank lines skipped). Every item is checked
/// before anything runs.
fn parse_script(text: &str, limits: &Limits) -> Result<Vec<String>, Usage> {
    let items: Vec<(usize, Value)> = if text.trim_start().starts_with('[') {
        if filecraft_model::json_depth_exceeds(text, limits.max_json_depth + 1) {
            return Err("script: nested too deeply".into());
        }
        let v: Value = serde_json::from_str(text).map_err(|e| format!("script: not valid JSON: {e}"))?;
        let Value::Array(a) = v else { return Err("script: not a JSON array".into()) };
        if a.len() > MAX_COMMANDS {
            return Err(format!("script: more than {MAX_COMMANDS} commands").into());
        }
        a.into_iter().enumerate().map(|(i, v)| (i + 1, v)).collect()
    } else {
        let mut items = Vec::new();
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            if items.len() == MAX_COMMANDS {
                return Err(format!("script: more than {MAX_COMMANDS} commands").into());
            }
            if line.len() > limits.max_request_bytes {
                return Err(format!("script line {}: request too large", i + 1).into());
            }
            if filecraft_model::json_depth_exceeds(line, limits.max_json_depth) {
                return Err(format!("script line {}: nested too deeply", i + 1).into());
            }
            let v: Value = serde_json::from_str(line).map_err(|e| format!("script line {}: not valid JSON: {e}", i + 1))?;
            items.push((i + 1, v));
        }
        items
    };
    if items.is_empty() {
        return Err("script: no commands".into());
    }
    items.iter().enumerate().map(|(n, (at, v))| script_item(v, n + 1, limits).map_err(|e| Usage(format!("script item {at}: {e}")))).collect()
}

fn read_script(path: &OsString) -> Result<String, Usage> {
    let mut buf = Vec::new();
    let res = if path == "-" {
        std::io::stdin().lock().take(MAX_SCRIPT_BYTES as u64 + 1).read_to_end(&mut buf)
    } else {
        std::fs::File::open(path).and_then(|f| f.take(MAX_SCRIPT_BYTES as u64 + 1).read_to_end(&mut buf))
    };
    res.map_err(|e| format!("--script {}: {e}", Path::new(path).display()))?;
    if buf.len() > MAX_SCRIPT_BYTES {
        return Err(format!("script larger than {} MiB", MAX_SCRIPT_BYTES >> 20).into());
    }
    String::from_utf8(buf).map_err(|_| "script: not UTF-8".into())
}

fn text(a: &OsString) -> Result<&str, Usage> {
    a.to_str().ok_or_else(|| Usage(format!("not valid UTF-8: {}", a.to_string_lossy())))
}

/// The sandbox subcommands (owner).
fn parse_sandbox(args: &[OsString], limits: &Limits) -> Result<Action, Usage> {
    let sub =
        args.first().map(text).transpose()?.ok_or("sandbox: which action? (list, inspect, diff, journal, validate, commit, discard, remove)")?;
    let id = || -> Result<String, Usage> {
        let id = args.get(1).map(text).transpose()?.ok_or_else(|| Usage(format!("sandbox {sub}: which sandbox ID?")))?;
        SandboxId::parse(id).ok_or_else(|| Usage(format!("not a sandbox ID: {id}")))?;
        Ok(id.to_owned())
    };
    let mut params = Map::new();
    let rest = match sub {
        "list" => &args[1..],
        "inspect" | "diff" | "journal" | "validate" | "commit" | "discard" | "remove" => {
            params.insert("id".into(), json!(id()?));
            &args[2..]
        }
        other => return Err(format!("sandbox: unknown action {other}").into()),
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let flag = text(a)?;
        let allowed = match sub {
            "diff" => &["--filter", "--offset", "--limit"][..],
            "journal" => &["--offset", "--limit"][..],
            _ => &[][..],
        };
        if !allowed.contains(&flag) {
            return Err(format!("sandbox {sub}: unexpected argument {flag}").into());
        }
        let v = it.next().map(text).transpose()?.ok_or_else(|| Usage(format!("{flag} needs a value")))?;
        let v = match flag {
            "--filter" => json!(v),
            _ => json!(v.parse::<u64>().map_err(|_| Usage(format!("{flag}: not a number: {v}")))?),
        };
        params.insert(flag.trim_start_matches("--").into(), v);
    }
    let action = match sub {
        "commit" => Some(Owner::Commit),
        "discard" => Some(Owner::Discard),
        "remove" => Some(Owner::Remove),
        _ => None,
    };
    if let Some(action) = action {
        return Ok(Action::Confirm { action, id: id()? });
    }
    let req = request("cli-1", &format!("sandbox.{sub}"), Value::Object(params));
    check(&req, limits).map_err(|e| Usage(e.message))?;
    Ok(Action::Run { requests: vec![req], keep_going: false })
}

struct Args {
    sandbox: Option<SandboxArg>,
    action: Action,
}

fn parse(argv: Vec<OsString>) -> Result<Args, Usage> {
    let limits = Limits::default();
    let mut sandbox = None;
    let mut i = 0;
    // Global options before the command.
    while let Some(a) = argv.get(i) {
        let s = text(a)?;
        let (flag, inline) = match s.split_once('=') {
            Some((f, v)) => (f, Some(v.to_owned())),
            None => (s, None),
        };
        match flag {
            "--help" | "-h" => return Ok(Args { sandbox: None, action: Action::Help }),
            "--version" => return Ok(Args { sandbox: None, action: Action::Version }),
            "--sandbox-open" => {
                let v = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        argv.get(i).map(text).transpose()?.ok_or("--sandbox-open needs a sandbox ID")?.to_owned()
                    }
                };
                if sandbox.is_some() {
                    return Err("--sandbox-open may be given only once".into());
                }
                sandbox = Some(SandboxArg::Open { id: SandboxId::parse(&v).ok_or_else(|| Usage(format!("--sandbox-open: not a sandbox ID: {v}")))? });
            }
            "--sandbox" | "--quota" | "--label" => {
                return Err(format!("{flag}: a new sandbox is created by filecraft-mcp --sandbox DIR or filecraft --sandbox DIR (§5a.8)").into());
            }
            _ if s.starts_with('-') => return Err(format!("unknown option {s}").into()),
            _ => break,
        }
        i += 1;
    }
    let command = argv.get(i).map(text).transpose()?.ok_or("which command? (list-commands, inspect, run, sandbox; --help)")?;
    let rest = &argv[i + 1..];
    let action = match command {
        "list-commands" | "inspect" => {
            if let Some(a) = rest.first() {
                return Err(format!("{command}: unexpected argument {}", a.to_string_lossy()).into());
            }
            let id = if command == "inspect" { "session.inspect" } else { "list_commands" };
            Action::Run { requests: vec![request("cli-1", id, json!({}))], keep_going: false }
        }
        "run" => {
            let (mut cmds, mut script, mut keep_going) = (Vec::new(), None, false);
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match text(a)? {
                    "--continue" => keep_going = true,
                    "--cmd" => cmds.push(text(it.next().ok_or("--cmd needs ID[=PARAMS_JSON]")?)?.to_owned()),
                    "--script" => {
                        if script.is_some() {
                            return Err("--script may be given only once".into());
                        }
                        script = Some(it.next().ok_or("--script needs a file (or - for stdin)")?.clone());
                    }
                    other => return Err(format!("run: unexpected argument {other}").into()),
                }
            }
            let requests = match (cmds.is_empty(), script) {
                (true, None) => return Err("run: give --cmd ID[=PARAMS_JSON] or --script FILE|-".into()),
                (false, Some(_)) => return Err("run: --cmd and --script exclude each other".into()),
                (false, None) => {
                    if cmds.len() > MAX_COMMANDS {
                        return Err(format!("run: more than {MAX_COMMANDS} commands").into());
                    }
                    cmds.iter().enumerate().map(|(n, c)| parse_cmd(c, n + 1, &limits)).collect::<Result<_, _>>()?
                }
                (true, Some(path)) => parse_script(&read_script(&path)?, &limits)?,
            };
            Action::Run { requests, keep_going }
        }
        "sandbox" => {
            if sandbox.is_some() {
                return Err("the sandbox commands belong to the owner, not to a sandbox agent (--sandbox-open); use run --cmd sandbox.inspect".into());
            }
            parse_sandbox(rest, &limits)?
        }
        other => return Err(format!("unknown command {other}").into()),
    };
    Ok(Args { sandbox, action })
}

/// The documented exit code of one response.
fn exit_code(resp: &Value) -> u8 {
    match resp["status"].as_str() {
        Some("ok") => match resp["data"]["state"].as_str() {
            Some("partial" | "cancelled" | "recovery_required") => 4,
            Some("failed") => 1,
            _ => 0,
        },
        _ => match resp["error"]["code"].as_str().and_then(ErrorCode::from_name) {
            Some(
                ErrorCode::InvalidRequest
                | ErrorCode::UnknownCommand
                | ErrorCode::InvalidParams
                | ErrorCode::UnsupportedContext
                | ErrorCode::Unimplemented,
            ) => 2,
            Some(ErrorCode::PolicyDenied | ErrorCode::OutsideRoot) => 3,
            Some(ErrorCode::RecoveryRequired) => 4,
            _ => 1,
        },
    }
}

fn exit_of_error(e: &FcError) -> u8 {
    exit_code(&json!({"status": "error", "error": {"code": e.code.as_str()}}))
}

/// Runs one request, prints its response line and any notices, returns the response.
fn execute(engine: &mut Engine, req: &str) -> Value {
    let resp: Value = serde_json::from_str(&engine.execute_json(req)).unwrap_or_else(|_| json!({"status": "error", "error": {"code": "io"}}));
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{resp}");
    let _ = out.flush();
    for ev in engine.pump() {
        if ev["event"] == "notice" {
            eprintln!("filecraft-cli: {}: {}", ev["level"].as_str().unwrap_or("notice"), ev["message"].as_str().unwrap_or(""));
        }
    }
    resp
}

fn run_all(engine: &mut Engine, requests: &[String], keep_going: bool) -> u8 {
    let mut first_failure = 0;
    for req in requests {
        let code = exit_code(&execute(engine, req));
        if code != 0 && first_failure == 0 {
            first_failure = code;
            if !keep_going {
                break;
            }
        }
    }
    first_failure
}

/// An error that never reached the engine, printed as a response line too.
fn refuse(id: &str, e: FcError) -> u8 {
    eprintln!("filecraft-cli: {}: {}", e.code.as_str(), e.message);
    println!("{}", filecraft_model::ResponseEnvelope::error(id, e.clone()).to_json());
    exit_of_error(&e)
}

/// The owner's commit, discard or remove (§5a.4): only with the sandbox ID typed on a terminal.
fn confirm(engine: &mut Engine, action: &Owner, id: &str) -> u8 {
    let verb = match action {
        Owner::Commit => "commit",
        Owner::Discard => "discard",
        Owner::Remove => "remove",
    };
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return refuse(
            "cli-1",
            FcError::new(ErrorCode::PolicyDenied, format!("sandbox {verb} needs a confirmation on a terminal (the owner types the sandbox ID)")),
        );
    }
    let mut generation = None;
    match action {
        Owner::Commit => {
            let val = execute(engine, &request("cli-validate", "sandbox.validate", json!({"id": id})));
            if val["status"] != "ok" {
                return exit_code(&val);
            }
            if val["data"]["ok"] != true {
                eprintln!("filecraft-cli: the sandbox has conflicts; nothing was committed");
                return 1;
            }
            generation = val["data"]["generation"].as_u64();
            summary(engine, id);
        }
        Owner::Discard => summary(engine, id),
        Owner::Remove => {
            let i = execute(engine, &request("cli-inspect", "sandbox.inspect", json!({"id": id})));
            if i["status"] != "ok" {
                return exit_code(&i);
            }
        }
    }
    eprint!("Type the sandbox ID to {verb} it ({id}): ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    if answer.trim() != id {
        eprintln!("filecraft-cli: not confirmed; nothing was done");
        return 4;
    }
    let params = match generation {
        Some(g) => json!({"id": id, "generation": g, "confirm": id}),
        None => json!({"id": id, "confirm": id}),
    };
    exit_code(&execute(engine, &request("cli-1", &format!("sandbox.{verb}"), params)))
}

/// What the owner is about to commit or discard, on the terminal.
fn summary(engine: &mut Engine, id: &str) {
    let d = engine.execute_json(&request("cli-diff", "sandbox.diff", json!({"id": id, "limit": 20})));
    let Ok(d) = serde_json::from_str::<Value>(&d) else { return };
    let c = &d["data"]["counts"];
    eprintln!(
        "sandbox {id}: {} created, {} modified, {} renamed, {} deleted",
        c["created"].as_u64().unwrap_or(0),
        c["modified"].as_u64().unwrap_or(0),
        c["renamed"].as_u64().unwrap_or(0),
        c["deleted"].as_u64().unwrap_or(0)
    );
    for item in d["data"]["items"].as_array().into_iter().flatten() {
        let path = |k: &str| item[k].as_str().map(str::to_owned).or_else(|| item[format!("{k}_bytes_hex")].as_str().map(|h| format!("<hex {h}>")));
        match (path("from_rel"), path("to_rel")) {
            (Some(f), Some(t)) if f != t => eprintln!("  {:<9} {f} -> {t}", item["kind"].as_str().unwrap_or("")),
            (f, t) => eprintln!("  {:<9} {}", item["kind"].as_str().unwrap_or(""), t.or(f).unwrap_or_default()),
        }
    }
    if d["data"]["next"].is_u64() {
        eprintln!("  … (filecraft-cli sandbox diff {id} shows everything)");
    }
}

fn context(policy: Option<AccessPolicy>, sandbox: Option<std::sync::Arc<filecraft_sandbox::Shared>>) -> Context {
    let mut ctx = Context::headless_cli();
    let agent = sandbox.is_some();
    if let Some(sb) = sandbox {
        // The agent role (§5a.4): only the sandbox, no launch, no owner commands.
        ctx = ctx.with_sandbox(sb);
    } else if let Some(dir) = filecraft_sandbox::Store::default_dir() {
        ctx = ctx.with_sandbox_store(dir);
    }
    // Git mounts (SPEC §17.4); refused by the engine in sandbox and restricted sessions.
    if let Some(git) = filecraft_engine::GitSetup::from_environment() {
        ctx = ctx.with_git(git);
    }
    if let Some(policy) = policy {
        ctx = ctx.with_access(std::sync::Arc::new(policy));
    }
    if let Some(dir) = launch::cache_dir().and_then(launch::private_dir) {
        ctx = ctx.with_spool_dir(dir);
    }
    if !agent && let Some(dir) = launch::state_dir().map(|d| d.join("journal")).and_then(launch::private_dir) {
        ctx = ctx.with_journal_dir(dir);
    }
    if let Some(dir) = launch::config_dir() {
        ctx = ctx.with_config_dir(dir);
    }
    if let Some(log) = launch::log() {
        ctx = ctx.with_log(log);
    }
    ctx
}

const COMMANDS: &[&str] = &["list-commands", "inspect", "run", "sandbox"];

/// Options come before the command: the first command word ends the lists of `--read-root` and
/// `--write-root` (a grant named like a command is written `./run`), and so does `--`.
fn split_command(argv: Vec<OsString>) -> (Vec<OsString>, Vec<OsString>) {
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].to_str().unwrap_or("");
        if a == "--" {
            let mut options = argv;
            let command = options.split_off(i);
            return (options, command.into_iter().skip(1).collect());
        }
        if COMMANDS.contains(&a) {
            let mut options = argv;
            let command = options.split_off(i);
            return (options, command);
        }
        // `--root DIR` and `--sandbox-open ID` take exactly one value, whatever it is.
        if a == "--root" || a == "--sandbox-open" {
            i += 1;
        }
        i += 1;
    }
    (argv, Vec::new())
}

fn main() -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let (options, command) = split_command(std::env::args_os().skip(1).collect());
    // Access flags first (ADDON §1): exit 2 before anything else starts.
    let (policy, rest) = match launch::access_gate(options, &cwd, LaunchKind::Local).map(|(p, mut rest)| {
        rest.extend(command);
        (p, rest)
    }) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("filecraft-cli: {}: {}", e.code.as_str(), e.message);
            return ExitCode::from(2);
        }
    };
    let args = match parse(rest) {
        Ok(a) => a,
        Err(Usage(msg)) => {
            eprintln!("filecraft-cli: {msg}\n(see filecraft-cli --help)");
            return ExitCode::from(2);
        }
    };
    match &args.action {
        Action::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Action::Version => {
            println!("filecraft-cli {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if let Some(policy) = &policy {
        for w in policy.warnings() {
            eprintln!("filecraft-cli: warning: {w}");
        }
    }
    let sandbox = match &args.sandbox {
        None => None,
        Some(arg) => match launch::open_sandbox(arg, &cwd, policy.as_ref()) {
            Ok(sb) => Some(sb.shared),
            Err(e) => {
                eprintln!("filecraft-cli: {}: {}", e.code.as_str(), e.message);
                return ExitCode::from(exit_of_error(&e));
            }
        },
    };
    let mut engine = Engine::new(context(policy, sandbox));
    // A sandbox session starts both panels at the sandbox root, as in the GUI and TUI (SB-T01).
    if let Some(root) = engine.sandbox_root() {
        for panel in ["right", "left"] {
            let _ = engine.execute_json(&request("start", "nav.goto", json!({"target": {"panel": panel}, "location": root.to_json()})));
        }
        let _ = engine.pump();
    }
    let code = match args.action {
        Action::Run { requests, keep_going } => run_all(&mut engine, &requests, keep_going),
        Action::Confirm { action, id } => confirm(&mut engine, &action, &id),
        Action::Help | Action::Version => 0,
    };
    ExitCode::from(code)
}
