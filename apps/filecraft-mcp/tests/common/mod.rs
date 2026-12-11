//! A real MCP stdio client for the tests (FC-MCP-01, SB-T08): spawns `filecraft-mcp` in a
//! hermetic environment, writes newline-delimited JSON-RPC to its stdin and reads its stdout line
//! by line, with a timeout so a hang fails the test instead of freezing it.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use serde_json::{Value, json};

pub const BIN: &str = env!("CARGO_BIN_EXE_filecraft-mcp");
pub const MODERN: &str = "2026-07-28";
const WAIT: Duration = Duration::from_secs(20);

/// The hermetic environment of one test: XDG directories under `home`.
pub fn command(home: &Path, cwd: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.args(args)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .current_dir(cwd);
    c
}

pub struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stderr: Receiver<String>,
    next_id: u64,
    /// Every line seen on stdout, for the "stdout is protocol only" checks.
    pub transcript: Vec<String>,
    /// `_meta` sent with modern requests; `None` = a legacy client after `initialize`.
    pub meta: Option<Value>,
}

impl Mcp {
    pub fn spawn(home: &Path, cwd: &Path, args: &[&str]) -> Mcp {
        let mut child =
            command(home, cwd, args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("spawn filecraft-mcp");
        let stdin = child.stdin.take();
        let (tx, lines) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines() {
                let Ok(l) = l else { break };
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let (etx, stderr) = channel();
        let err = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(err).lines() {
                let Ok(l) = l else { break };
                if etx.send(l).is_err() {
                    break;
                }
            }
        });
        Mcp { child, stdin, lines, stderr, next_id: 1, transcript: Vec::new(), meta: Some(modern_meta("filecraft-test", "1.0")) }
    }

    pub fn send_raw(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    pub fn send(&mut self, msg: &Value) {
        let mut line = msg.to_string().into_bytes();
        line.push(b'\n');
        self.send_raw(&line);
    }

    /// The next stdout line as JSON (fails on a timeout or a non-JSON line).
    pub fn recv(&mut self) -> Value {
        let line = match self.lines.recv_timeout(WAIT) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) => panic!("no answer from filecraft-mcp within {WAIT:?}; stderr: {}", self.stderr_text()),
            Err(RecvTimeoutError::Disconnected) => panic!("filecraft-mcp closed stdout; stderr: {}", self.stderr_text()),
        };
        self.transcript.push(line.clone());
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("stdout line is not JSON-RPC: {line:?}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        v
    }

    /// No further stdout line within `wait`.
    pub fn silent_for(&mut self, wait: Duration) -> bool {
        match self.lines.recv_timeout(wait) {
            Ok(l) => {
                self.transcript.push(l.clone());
                panic!("unexpected stdout line: {l}")
            }
            Err(_) => true,
        }
    }

    /// A request; returns the whole JSON-RPC response (result or error).
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let mut params = params;
        if let Some(meta) = &self.meta
            && params.get("_meta").is_none()
        {
            params["_meta"] = meta.clone();
        }
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let v = self.recv();
        assert_eq!(v["id"], id, "responses come in order: {v}");
        v
    }

    pub fn result(&mut self, method: &str, params: Value) -> Value {
        let v = self.request(method, params);
        assert!(v.get("error").is_none(), "{method}: {v}");
        v["result"].clone()
    }

    /// `tools/call`: the tool result (content, structuredContent, isError).
    pub fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.result("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    /// `execute` of one catalog command: the response envelope.
    pub fn exec(&mut self, command: &str, params: Value) -> Value {
        let r = self.call("execute", json!({"command": command, "params": params}));
        let env = r["structuredContent"].clone();
        assert_eq!(r["isError"], env["status"] == "error", "isError follows the envelope: {r}");
        let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().expect("text content")).expect("text is the JSON envelope");
        assert_eq!(text, env, "text and structured content agree");
        env
    }

    pub fn ok(&mut self, command: &str, params: Value) -> Value {
        let env = self.exec(command, params);
        assert_eq!(env["status"], "ok", "{command}: {env}");
        env["data"].clone()
    }

    pub fn code(&mut self, command: &str, params: Value) -> String {
        self.exec(command, params)["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
    }

    pub fn close_stdin(&mut self) {
        self.stdin.take();
    }

    /// Closes stdin and waits for the exit code.
    pub fn finish(mut self) -> (Option<i32>, Vec<String>, String) {
        self.close_stdin();
        let status = crate::common::wait(&mut self.child);
        while let Ok(l) = self.lines.recv_timeout(Duration::from_millis(200)) {
            self.transcript.push(l);
        }
        let err = self.stderr_text();
        (status, self.transcript.clone(), err)
    }

    pub fn stderr_text(&self) -> String {
        let mut s = String::new();
        while let Ok(l) = self.stderr.try_recv() {
            s.push_str(&l);
            s.push('\n');
        }
        s
    }

    /// Waits for an operation handle to reach a terminal state (FC-MCP-02).
    pub fn wait_terminal(&mut self, op: u64) -> Value {
        for _ in 0..400 {
            let st = self.ok("operation.status", json!({"id": op}));
            if ["completed", "cancelled", "partial", "failed", "recovery_required"].contains(&st["state"].as_str().unwrap_or("")) {
                return st;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("operation {op} never finished");
    }

    pub fn wait_state(&mut self, op: u64, states: &[&str]) -> Value {
        for _ in 0..400 {
            let st = self.ok("operation.status", json!({"id": op}));
            if states.contains(&st["state"].as_str().unwrap_or("")) {
                return st;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("operation {op} never reached {states:?}");
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn wait(child: &mut Child) -> Option<i32> {
    for _ in 0..400 {
        if let Ok(Some(s)) = child.try_wait() {
            return s.code();
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("filecraft-mcp did not exit after stdin closed");
}

pub fn modern_meta(name: &str, version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientInfo": {"name": name, "version": version},
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

pub fn home(t: &filecraft_testkit::TempDir) -> PathBuf {
    t.dir("home")
}

/// Every stdout line is a JSON-RPC 2.0 message (nothing else ever reaches stdout).
pub fn assert_protocol_only(lines: &[String]) {
    for l in lines {
        let v: Value = serde_json::from_str(l).unwrap_or_else(|_| panic!("not JSON-RPC on stdout: {l:?}"));
        assert_eq!(v["jsonrpc"], "2.0", "{l}");
        assert!(v.get("id").is_some(), "the server sends responses only (no notifications without a request): {l}");
    }
}
