//! MCP adapter (SPEC §11, FC-MCP-01/02, D-01): JSON-RPC 2.0 over stdio onto the engine's command
//! catalog, without an MCP SDK.
//!
//! Dual-era (MCP versioning): the current revision **2026-07-28** is stateless — every request
//! names its protocol version, client and capabilities in `_meta`, and `server/discover` tells the
//! client what the server speaks; an `initialize` request instead selects the legacy handshake of
//! **2025-11-25** or **2025-06-18** for the rest of the process. Either way the four tools are the
//! same: `list_commands`, `execute`, `batch`, `inspect_state`.
//!
//! stdout carries protocol messages only; the adapter itself never prints (FC-AP-06, §11.2).
//! Inputs are bounded before parsing (FC-SEC-05): message size, JSON depth, batch length.

use std::io::{BufRead, Write};

use filecraft_engine::Engine;
use serde_json::{Map, Value, json};

/// The current MCP revision, served statelessly.
pub const MODERN: &str = "2026-07-28";
/// Revisions served after an `initialize` handshake (the first is offered to unknown versions).
pub const LEGACY: &[&str] = &["2025-11-25", "2025-06-18"];
/// The largest message read from stdin; a longer line is refused and skipped.
pub const MAX_MESSAGE_BYTES: usize = 8 << 20;
/// The deepest JSON nesting of a message (a command envelope allows 32 inside it).
pub const MAX_DEPTH: usize = 64;
/// The most commands in one `batch` call.
pub const MAX_BATCH: usize = 100;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
/// `UnsupportedProtocolVersionError` (2026-07-28).
const UNSUPPORTED_VERSION: i64 = -32022;

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const INSTRUCTIONS: &str = "FileCraft file manager. `execute` runs one command of the catalog \
({command, params}); `list_commands` shows every command with its parameters and whether this \
session may run it; `batch` runs several in order (stops at the first error unless on_error is \
continue; no rollback); `inspect_state` shows the panels, the access policy and the sandbox. \
Locations are JSON objects: {\"kind\":\"local\",\"path\":\"/…\"} (paths are virtual, `/` is the \
session root), {\"kind\":\"sandbox\",\"id\":…,\"rel\":\"…\"} in a sandbox, \
{\"kind\":\"archive\",\"container\":<location>,\"entry\":\"/…\"} inside ZIP/TAR. File operations \
return an operation_id: follow it with operation.status, answer questions with \
operation.resolve_collision, stop it with operation.cancel.";

/// Who the client says it is (`clientInfo`); declared, never verified (FC-SB-11).
#[derive(Clone, Debug, PartialEq)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

impl ClientInfo {
    /// Bounded and printable: control characters dropped, at most 64 characters each.
    fn from_json(v: &Value) -> Option<ClientInfo> {
        let clean =
            |s: Option<&str>| -> String { s.unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect::<String>().trim().to_owned() };
        let name = clean(v.get("name").and_then(Value::as_str));
        (!name.is_empty()).then(|| ClientInfo { name, version: clean(v.get("version").and_then(Value::as_str)) })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Era {
    Modern,
    Legacy,
}

/// A JSON-RPC error (protocol level, apart from tool errors).
struct RpcError {
    code: i64,
    message: String,
    data: Option<Value>,
}

fn rpc(code: i64, message: impl Into<String>) -> RpcError {
    RpcError { code, message: message.into(), data: None }
}

fn error_response(id: Value, e: RpcError) -> Value {
    let mut err = json!({"code": e.code, "message": e.message});
    if let Some(d) = e.data {
        err["data"] = d;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": err})
}

fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY.iter().copied()).collect()
}

fn command_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "A command ID from list_commands, e.g. nav.goto, file.copy."},
            "params": {"type": "object", "description": "The command's parameters (see list_commands)."},
            "request_id": {"type": "string", "description": "Echoed in the response envelope."}
        },
        "required": ["command"],
        "additionalProperties": false
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "batch",
            "description": "Runs several catalog commands in order and returns their response envelopes. Stops at the first error unless on_error is \"continue\"; nothing is rolled back.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "commands": {"type": "array", "maxItems": MAX_BATCH, "items": command_schema()},
                    "on_error": {"type": "string", "enum": ["stop", "continue"], "default": "stop"}
                },
                "required": ["commands"],
                "additionalProperties": false
            }
        },
        {
            "name": "execute",
            "description": "Runs one catalog command and returns its response envelope {status, data | error}. File operations answer with an operation_id to follow with operation.status.",
            "inputSchema": command_schema()
        },
        {
            "name": "inspect_state",
            "description": "The session: panels and tabs, the access policy (virtual root, grants) and the sandbox, if any.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "list_commands",
            "description": "Every command of the catalog with its parameters, scope and whether this session may run it.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        }
    ])
}

/// Called with every newly declared client.
type ClientHook = Box<dyn FnMut(&ClientInfo)>;

/// One MCP server over one engine session.
pub struct Server {
    engine: Engine,
    /// The legacy revision negotiated by `initialize`, if the client chose that era.
    legacy: Option<&'static str>,
    client: Option<ClientInfo>,
    on_client: Option<ClientHook>,
    next_request: u64,
    name: String,
    version: String,
}

impl Server {
    pub fn new(engine: Engine) -> Server {
        Server {
            engine,
            legacy: None,
            client: None,
            on_client: None,
            next_request: 1,
            name: "filecraft-mcp".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    /// Called whenever the declared client changes (a new `clientInfo`), e.g. to record it with
    /// the sandbox (FC-SB-11).
    pub fn on_client(mut self, f: impl FnMut(&ClientInfo) + 'static) -> Server {
        self.on_client = Some(Box::new(f));
        self
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The client as last declared.
    pub fn client(&self) -> Option<&ClientInfo> {
        self.client.as_ref()
    }

    fn server_info(&self) -> Value {
        json!({"name": self.name, "version": self.version})
    }

    fn note_client(&mut self, v: Option<&Value>) {
        let Some(info) = v.and_then(ClientInfo::from_json) else { return };
        if self.client.as_ref() != Some(&info) {
            // FC-SB-11: a sandbox records who its writer's client says it is.
            if let Err(e) = self.engine.declare_agent(&info.name, &info.version) {
                eprintln!("filecraft-mcp: warning: the client could not be recorded with the sandbox: {}", e.message);
            }
            if let Some(f) = &mut self.on_client {
                f(&info);
            }
            self.client = Some(info);
        }
    }

    /// Serves newline-delimited messages until the end of `input`. Each line is bounded by
    /// [`MAX_MESSAGE_BYTES`] before it is parsed; an oversized line is refused and skipped.
    pub fn serve(&mut self, input: &mut impl BufRead, output: &mut impl Write) -> std::io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let mut too_big = false;
            let mut eof = false;
            loop {
                let buf = input.fill_buf()?;
                if buf.is_empty() {
                    eof = true;
                    break;
                }
                let (chunk, done) = match buf.iter().position(|&b| b == b'\n') {
                    Some(i) => (&buf[..i], i + 1),
                    None => (buf, buf.len()),
                };
                if !too_big {
                    if line.len() + chunk.len() > MAX_MESSAGE_BYTES {
                        too_big = true;
                        line.clear();
                    } else {
                        line.extend_from_slice(chunk);
                    }
                }
                let newline = done > chunk.len();
                input.consume(done);
                if newline {
                    break;
                }
            }
            let response = if too_big {
                Some(error_response(Value::Null, rpc(INVALID_REQUEST, format!("message larger than {} MiB", MAX_MESSAGE_BYTES >> 20))))
            } else if line.iter().all(u8::is_ascii_whitespace) {
                None
            } else {
                self.handle(&line)
            };
            if let Some(r) = response {
                let mut out = r.to_string().into_bytes();
                out.push(b'\n');
                output.write_all(&out)?;
                output.flush()?;
            }
            if eof {
                return Ok(());
            }
        }
    }

    /// One message in, at most one response out (none for notifications).
    pub fn handle(&mut self, message: &[u8]) -> Option<Value> {
        let Ok(text) = std::str::from_utf8(message) else {
            return Some(error_response(Value::Null, rpc(PARSE_ERROR, "message is not UTF-8")));
        };
        if filecraft_model::json_depth_exceeds(text, MAX_DEPTH) {
            return Some(error_response(Value::Null, rpc(INVALID_REQUEST, "message nested too deeply")));
        }
        let v: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return Some(error_response(Value::Null, rpc(PARSE_ERROR, "message is not valid JSON"))),
        };
        let Some(obj) = v.as_object() else {
            return Some(error_response(Value::Null, rpc(INVALID_REQUEST, "a message is one JSON object (no JSON-RPC batches)")));
        };
        let id = obj.get("id").cloned();
        let valid_id = id.as_ref().is_none_or(|i| i.is_string() || i.is_i64() || i.is_u64() || i.is_null());
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || !valid_id {
            return Some(error_response(id.filter(|_| valid_id).unwrap_or(Value::Null), rpc(INVALID_REQUEST, "not a JSON-RPC 2.0 message")));
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // A response from the client: this server sends no requests, so there is nothing to match.
            return id.map(|i| error_response(i, rpc(INVALID_REQUEST, "missing method")));
        };
        let params = match obj.get("params") {
            None => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return id.map(|i| error_response(i, rpc(INVALID_REQUEST, "params must be an object"))),
        };
        let Some(id) = id else {
            // Notifications (`notifications/initialized`, `notifications/cancelled`, …): nothing
            // to answer; requests here finish before the next message is read.
            return None;
        };
        Some(match self.request(method, &params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(e) => error_response(id, e),
        })
    }

    fn era(&mut self, method: &str, params: &Map<String, Value>) -> Result<Era, RpcError> {
        let meta = params.get("_meta").and_then(Value::as_object);
        if let Some(v) = meta.and_then(|m| m.get(META_VERSION)) {
            let requested = v.as_str().unwrap_or("");
            if requested != MODERN {
                let mut e = rpc(UNSUPPORTED_VERSION, "Unsupported protocol version");
                e.data = Some(json!({"supported": supported(), "requested": v}));
                return Err(e);
            }
            self.note_client(meta.and_then(|m| m.get(META_CLIENT)));
            return Ok(Era::Modern);
        }
        if self.legacy.is_some() || method == "ping" {
            return Ok(Era::Legacy);
        }
        Err(rpc(
            INVALID_REQUEST,
            format!("no protocol version: name {MODERN} in _meta[\"{META_VERSION}\"], or start with initialize ({})", LEGACY.join(", ")),
        ))
    }

    fn request(&mut self, method: &str, params: &Map<String, Value>) -> Result<Value, RpcError> {
        if method == "initialize" {
            return Ok(self.initialize(params));
        }
        if method == "server/discover" {
            if let Some(meta) = params.get("_meta").and_then(Value::as_object) {
                self.note_client(meta.get(META_CLIENT));
            }
            return Ok(self.modern(json!({
                "supportedVersions": supported(),
                "capabilities": {"tools": {}},
                "instructions": INSTRUCTIONS,
                "ttlMs": 3_600_000,
                "cacheScope": "private",
            })));
        }
        let era = self.era(method, params)?;
        let result = match method {
            "ping" => json!({}),
            "tools/list" => {
                let mut r = json!({"tools": tools()});
                if era == Era::Modern {
                    r["ttlMs"] = json!(3_600_000);
                    r["cacheScope"] = json!("private");
                }
                r
            }
            "tools/call" => self.call(params)?,
            other => return Err(rpc(METHOD_NOT_FOUND, format!("method not found: {other}"))),
        };
        Ok(match era {
            Era::Modern => self.modern(result),
            Era::Legacy => result,
        })
    }

    /// Adds what every 2026-07-28 result carries.
    fn modern(&self, mut result: Value) -> Value {
        result["resultType"] = json!("complete");
        let meta = result.get("_meta").cloned().unwrap_or_else(|| json!({}));
        result["_meta"] = meta;
        result["_meta"][META_SERVER] = self.server_info();
        result
    }

    fn initialize(&mut self, params: &Map<String, Value>) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
        let version = LEGACY.iter().copied().find(|v| *v == asked).unwrap_or(LEGACY[0]);
        self.legacy = Some(version);
        self.note_client(params.get("clientInfo"));
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": self.server_info(),
            "instructions": INSTRUCTIONS,
        })
    }

    fn call(&mut self, params: &Map<String, Value>) -> Result<Value, RpcError> {
        if let Some(k) = params.keys().find(|k| !["name", "arguments", "_meta"].contains(&k.as_str())) {
            return Err(rpc(INVALID_PARAMS, format!("tools/call: unexpected field {k}")));
        }
        let name = params.get("name").and_then(Value::as_str).ok_or_else(|| rpc(INVALID_PARAMS, "tools/call: missing name"))?;
        let args = match params.get("arguments") {
            None => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err(rpc(INVALID_PARAMS, "tools/call: arguments must be an object")),
        };
        self.pump();
        let structured = match name {
            "list_commands" | "inspect_state" => {
                no_arguments(name, &args)?;
                let command = if name == "list_commands" { "list_commands" } else { "session.inspect" };
                let env = self.execute(&json!({"command": command}))?;
                if env["status"] != "ok" {
                    return Ok(tool_result(env, true));
                }
                env["data"].clone()
            }
            "execute" => {
                let env = self.execute(&Value::Object(args))?;
                let failed = env["status"] == "error";
                self.pump();
                return Ok(tool_result(env, failed));
            }
            "batch" => {
                let r = self.batch(&args)?;
                self.pump();
                return Ok(r);
            }
            other => return Err(rpc(INVALID_PARAMS, format!("unknown tool {other}"))),
        };
        Ok(tool_result(structured, false))
    }

    /// One command from `{command, params?, request_id?}` through the engine's wire boundary.
    fn execute(&mut self, item: &Value) -> Result<Value, RpcError> {
        let obj = item.as_object().ok_or_else(|| rpc(INVALID_PARAMS, "a command is an object"))?;
        if let Some(k) = obj.keys().find(|k| !["command", "params", "request_id"].contains(&k.as_str())) {
            return Err(rpc(INVALID_PARAMS, format!("unexpected argument {k}")));
        }
        let command = obj.get("command").and_then(Value::as_str).ok_or_else(|| rpc(INVALID_PARAMS, "missing command"))?;
        let params = match obj.get("params") {
            None => json!({}),
            Some(p @ Value::Object(_)) => p.clone(),
            Some(_) => return Err(rpc(INVALID_PARAMS, "params must be an object")),
        };
        let request_id = match obj.get("request_id") {
            None => {
                let id = format!("mcp-{}", self.next_request);
                self.next_request += 1;
                id
            }
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(rpc(INVALID_PARAMS, "request_id must be a string")),
        };
        let req = json!({"schema": 1, "request_id": request_id, "command": command, "params": params}).to_string();
        serde_json::from_str(&self.engine.execute_json(&req)).map_err(|_| rpc(-32603, "internal error"))
    }

    fn batch(&mut self, args: &Map<String, Value>) -> Result<Value, RpcError> {
        if let Some(k) = args.keys().find(|k| !["commands", "on_error"].contains(&k.as_str())) {
            return Err(rpc(INVALID_PARAMS, format!("unexpected argument {k}")));
        }
        let commands = args.get("commands").and_then(Value::as_array).ok_or_else(|| rpc(INVALID_PARAMS, "commands must be an array"))?;
        let keep_going = match args.get("on_error").map(|v| v.as_str()) {
            None | Some(Some("stop")) => false,
            Some(Some("continue")) => true,
            _ => return Err(rpc(INVALID_PARAMS, "on_error is stop or continue")),
        };
        if commands.len() > MAX_BATCH {
            return Err(rpc(INVALID_PARAMS, format!("at most {MAX_BATCH} commands in one batch")));
        }
        // The shape of every item first: a malformed batch runs nothing.
        for c in commands {
            let ok = c.as_object().is_some_and(|o| {
                o.get("command").is_some_and(Value::is_string)
                    && o.get("params").is_none_or(Value::is_object)
                    && o.get("request_id").is_none_or(Value::is_string)
                    && o.keys().all(|k| ["command", "params", "request_id"].contains(&k.as_str()))
            });
            if !ok {
                return Err(rpc(INVALID_PARAMS, "every command is {command, params?, request_id?}"));
            }
        }
        let mut results = Vec::new();
        let mut stopped_at = None;
        let mut failed = false;
        for (i, c) in commands.iter().enumerate() {
            let env = self.execute(c)?;
            let error = env["status"] == "error";
            results.push(env);
            if error {
                failed = true;
                if !keep_going {
                    stopped_at = Some(i);
                    break;
                }
            }
        }
        let mut s = json!({"results": results, "completed": results_len(&stopped_at, commands.len())});
        if let Some(i) = stopped_at {
            s["stopped_at"] = json!(i);
        }
        Ok(tool_result(s, failed))
    }

    /// Finished background work: notices go to stderr's log, never to stdout.
    fn pump(&mut self) {
        for ev in self.engine.pump() {
            if ev["event"] == "notice" {
                eprintln!("filecraft-mcp: {}: {}", ev["level"].as_str().unwrap_or("notice"), ev["message"].as_str().unwrap_or(""));
            }
        }
    }
}

fn results_len(stopped_at: &Option<usize>, total: usize) -> usize {
    stopped_at.map_or(total, |i| i + 1)
}

fn no_arguments(tool: &str, args: &Map<String, Value>) -> Result<(), RpcError> {
    match args.keys().next() {
        Some(k) => Err(rpc(INVALID_PARAMS, format!("{tool} takes no arguments (got {k})"))),
        None => Ok(()),
    }
}

/// A tool result: the structured value, also as JSON text for clients without structured content.
fn tool_result(structured: Value, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": structured.to_string()}],
        "structuredContent": structured,
        "isError": is_error,
    })
}
