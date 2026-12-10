//! Cross-component test harness and the headless test frontend (SPEC §13, FC-ARC-10 f).
//!
//! [`HeadlessFrontend`] is a second frontend next to the GUI: it drives FileCraft only through
//! JSON command envelopes and reads only JSON responses. Scenarios written against it prove that
//! every function is reachable without egui, and that a future TUI needs no engine changes.

pub mod scenarios;

use filecraft_engine::{Context, Engine};
use serde_json::{Value, json};

pub struct HeadlessFrontend {
    engine: Engine,
    next_id: u64,
    /// Every request and response, for test reports.
    pub transcript: Vec<(Value, Value)>,
}

impl HeadlessFrontend {
    pub fn new(ctx: Context) -> Self {
        HeadlessFrontend { engine: Engine::new(ctx), next_id: 1, transcript: Vec::new() }
    }

    /// Sends one command and returns the full response envelope.
    pub fn send(&mut self, command: &str, params: Value) -> Value {
        let request = json!({"schema": 1, "request_id": format!("h{}", self.next_id), "command": command, "params": params});
        self.next_id += 1;
        let response: Value = serde_json::from_str(&self.engine.execute_json(&request.to_string())).expect("the engine always answers with JSON");
        assert_eq!(response["request_id"], request["request_id"], "response must echo the request id");
        self.transcript.push((request, response.clone()));
        response
    }

    /// Sends a command that must succeed and returns its data.
    pub fn ok(&mut self, command: &str, params: Value) -> Value {
        let r = self.send(command, params);
        assert_eq!(r["status"], "ok", "{command} failed: {r}");
        r["data"].clone()
    }
}
