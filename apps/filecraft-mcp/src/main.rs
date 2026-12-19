//! FileCraft MCP server (FC-MCP-01, §5a.8, D-17): MCP over stdio for one agent.
//!
//! It starts only confined: with `--root DIR` (and `--read-root`/`--write-root`; the root alone
//! grants no writes, ADDON §3) or as the agent of a sandbox (`--sandbox DIR`, `--sandbox-open ID`).
//! A bad configuration ends with exit code 2 before the protocol starts. stdout carries the
//! protocol only; warnings and diagnostics go to stderr.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use filecraft_engine::access::{AccessPolicy, LaunchKind};
use filecraft_engine::launch::{self, SandboxArg};
use filecraft_engine::{Context, Engine};
use filecraft_mcp_adapter::Server;
use filecraft_model::SandboxId;

const USAGE: &str = "usage: filecraft-mcp ACCESS | SANDBOX
MCP server on stdin/stdout (protocol 2026-07-28; 2025-11-25 and 2025-06-18 through initialize).

ACCESS (ADDON Access Policy; JSON paths are virtual, `/` = DIR):
  --root DIR                 required without a sandbox
  --read-root PATH...        readable subtrees (relative to --root), `*` = all
  --write-root PATH...       writable subtrees; without it nothing is writable
  --restrictive-root[=BOOL]  every listed path must already exist

SANDBOX (SandboxFS: changes stay in the sandbox until its owner commits them):
  --sandbox DIR [--quota SIZE] [--label TEXT]   new sandbox over DIR (quota default 2GiB)
  --sandbox-open ID                             continue the sandbox ID
  With ACCESS as well, the base must lie in the readable area of the root.

  --help, --version";

fn fail(msg: &str) -> ExitCode {
    eprintln!("filecraft-mcp: {msg}");
    ExitCode::from(2)
}

enum Parsed {
    Help,
    Version,
    Run(Option<SandboxArg>),
}

fn parse(args: Vec<OsString>) -> Result<Parsed, String> {
    let (mut dir, mut open, mut quota, mut label) = (None, None, None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let s = a.to_str().ok_or_else(|| format!("not valid UTF-8: {}", a.to_string_lossy()))?.to_owned();
        let (flag, inline) = match s.split_once('=') {
            Some((f, v)) => (f.to_owned(), Some(OsString::from(v))),
            None => (s.clone(), None),
        };
        match flag.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--version" => return Ok(Parsed::Version),
            "--sandbox" | "--sandbox-open" | "--quota" | "--label" => {
                let v = match inline {
                    Some(v) => v,
                    None => it.next().filter(|v| !v.to_str().is_some_and(|t| t.starts_with("--"))).ok_or_else(|| format!("{flag} needs a value"))?,
                };
                let text = || v.to_str().map(str::to_owned).ok_or_else(|| format!("{flag}: not valid UTF-8"));
                match flag.as_str() {
                    "--sandbox" => dir = Some(PathBuf::from(&v)),
                    "--sandbox-open" => open = Some(text()?),
                    "--quota" => quota = Some(launch::parse_size(&text()?).ok_or_else(|| format!("--quota: not a size: {}", v.to_string_lossy()))?),
                    _ => label = Some(text()?),
                }
            }
            _ => return Err(format!("unknown option {s} (see --help)")),
        }
    }
    let sandbox = match (dir, open) {
        (Some(_), Some(_)) => return Err("--sandbox and --sandbox-open exclude each other".into()),
        (Some(base), None) => Some(SandboxArg::Create { base, quota: quota.unwrap_or(filecraft_sandbox::DEFAULT_QUOTA), label }),
        (None, Some(id)) => {
            if quota.is_some() || label.is_some() {
                return Err("--quota and --label belong to a new sandbox (--sandbox DIR)".into());
            }
            Some(SandboxArg::Open { id: SandboxId::parse(&id).ok_or_else(|| format!("--sandbox-open: not a sandbox ID: {id}"))? })
        }
        (None, None) if quota.is_some() || label.is_some() => return Err("--quota and --label need --sandbox DIR".into()),
        (None, None) => None,
    };
    Ok(Parsed::Run(sandbox))
}

fn context(policy: Option<AccessPolicy>, sandbox: Option<std::sync::Arc<filecraft_sandbox::Shared>>) -> Result<Context, String> {
    let policy = policy.map(std::sync::Arc::new);
    let mut ctx = match (sandbox, policy) {
        (Some(sb), policy) => {
            let mut ctx = Context::sandbox_agent(sb);
            if let Some(p) = policy {
                ctx = ctx.with_access(p);
            }
            ctx
        }
        (None, Some(policy)) => {
            let ctx = Context::automation(policy).map_err(|e| format!("{}: {}", e.code.as_str(), e.message))?;
            match launch::state_dir().map(|d| d.join("journal")).and_then(launch::private_dir) {
                Some(dir) => ctx.with_journal_dir(dir),
                None => ctx,
            }
        }
        (None, None) => {
            return Err("needs --root DIR (with --read-root/--write-root) or a sandbox (--sandbox DIR, --sandbox-open ID); see --help".into());
        }
    };
    ctx = ctx.with_background_operations();
    if let Some(dir) = launch::cache_dir().and_then(launch::private_dir) {
        ctx = ctx.with_spool_dir(dir);
    }
    if let Some(dir) = launch::config_dir() {
        // Read for archive limits and ZIP writing (D-27); automation never changes configuration.
        ctx = ctx.with_config_dir(dir);
    }
    if let Some(log) = launch::log() {
        ctx = ctx.with_log(log);
    }
    Ok(ctx)
}

fn main() -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    // Access flags first (ADDON §1): exit 2 before anything starts, the protocol included.
    let (policy, rest) = match launch::access_gate(std::env::args_os().skip(1).collect(), &cwd, LaunchKind::Automation) {
        Ok(r) => r,
        Err(e) => return fail(&format!("{}: {}", e.code.as_str(), e.message)),
    };
    let sandbox_arg = match parse(rest) {
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Version) => {
            println!("filecraft-mcp {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Run(s)) => s,
        Err(msg) => return fail(&msg),
    };
    if policy.is_none() && sandbox_arg.is_none() {
        return fail("needs --root DIR (with --read-root/--write-root) or a sandbox (--sandbox DIR, --sandbox-open ID); see --help");
    }
    if let Some(policy) = &policy {
        for w in policy.warnings() {
            eprintln!("filecraft-mcp: warning: {w}");
        }
    }
    let sandbox = match &sandbox_arg {
        None => None,
        Some(arg) => match launch::open_sandbox(arg, &cwd, policy.as_ref()) {
            Ok(opened) => {
                let id = opened.shared.id().as_hex();
                if opened.created {
                    eprintln!("filecraft-mcp: sandbox {id} created (continue with --sandbox-open {id}; review with filecraft-cli sandbox diff {id})");
                }
                Some(opened.shared)
            }
            Err(e) => return fail(&format!("{}: {}", e.code.as_str(), e.message)),
        },
    };
    let ctx = match context(policy, sandbox) {
        Ok(c) => c,
        Err(msg) => return fail(&msg),
    };
    let mut engine = Engine::new(ctx);
    if let Some(root) = engine.sandbox_root() {
        for panel in ["right", "left"] {
            let req = serde_json::json!({"schema": 1, "request_id": "start", "command": "nav.goto",
                "params": {"target": {"panel": panel}, "location": root.to_json()}});
            let _ = engine.execute_json(&req.to_string());
        }
        let _ = engine.pump();
    }
    let mut server = Server::new(engine);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match server.serve(&mut stdin.lock(), &mut stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("filecraft-mcp: stdio: {e}");
            ExitCode::FAILURE
        }
    }
}
