//! FC-CMD-01: what holds for every command of the catalogue, taken from `list_commands`, so that a
//! new command is covered the day it is added: bad parameters change nothing, the session's
//! policy decides, any plausible request gets an answer, and some test runs it for real.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Map, Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

fn commands(e: &mut Engine) -> Vec<Value> {
    let v = run(e, "list_commands", json!({}));
    let c = v["data"]["commands"].as_array().unwrap().clone();
    assert!(c.len() > 120, "the catalogue is there: {}", c.len());
    c
}

fn params(c: &Value) -> &[Value] {
    c["params"].as_array().map_or(&[], Vec::as_slice)
}

/// A value of the declared type that names nothing that exists.
fn plausible(ty: &str, dir: &str) -> Value {
    match ty {
        "string" => json!("nothing-like-that"),
        "name" => json!("nothing"),
        "bool" => json!(false),
        "uint" => json!(7),
        "int" => json!(-3),
        "object" => json!({}),
        "array" => json!(["nothing"]),
        "location" => json!({"kind": "local", "path": format!("{dir}/nothing")}),
        "locations" => json!([{"kind": "local", "path": format!("{dir}/nothing")}]),
        "target" => json!({"panel": "right"}),
        "any" => json!("nothing"),
        other => panic!("a parameter type this test does not know: {other}"),
    }
}

fn required(c: &Value, dir: &str) -> Map<String, Value> {
    params(c)
        .iter()
        .filter(|p| p["required"] == true)
        .map(|p| (p["name"].as_str().unwrap().to_owned(), plausible(p["type"].as_str().unwrap(), dir)))
        .collect()
}

fn all_params(c: &Value, dir: &str) -> Map<String, Value> {
    params(c).iter().map(|p| (p["name"].as_str().unwrap().to_owned(), plausible(p["type"].as_str().unwrap(), dir))).collect()
}

/// Every file below `dir` with its content.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if e.is_dir() {
                stack.push(e.clone());
                out.insert(e, None);
            } else {
                let data = std::fs::read(&e).unwrap();
                out.insert(e, Some(data));
            }
        }
    }
    out
}

struct Setup {
    t: TempDir,
    engine: Engine,
}

/// A person's session with a window: every scope is open.
fn person() -> Setup {
    let t = TempDir::new("catalogue");
    t.file("d/a.txt", b"a");
    t.file("d/sub/b.txt", b"b");
    let base = t.path();
    let ctx = Context::desktop()
        .synchronous()
        .with_launch(vec!["/bin/false".into()])
        .with_config_dir(base.join("state/config"))
        .with_state_dir(base.join("state/state"))
        .with_trash_dir(base.join("state/trash"))
        .with_journal_dir(base.join("state/journal"));
    let mut engine = Engine::new(ctx);
    for panel in ["right", "left"] {
        let v = run(
            &mut engine,
            "nav.goto",
            json!({"target": {"panel": panel}, "location": {"kind": "local", "path": base.join("d").to_str().unwrap()}}),
        );
        assert_eq!(v["status"], "ok", "{v}");
    }
    Setup { t, engine }
}

#[test]
fn bad_parameters_are_refused_by_every_command_and_change_nothing() {
    let Setup { t, mut engine } = person();
    let d = t.path().join("d");
    let dir = d.to_str().unwrap().to_owned();
    let before = tree(&d);
    let state = run(&mut engine, "session.inspect", json!({}));
    for c in commands(&mut engine) {
        let id = c["id"].as_str().unwrap();
        let good = required(&c, &dir);
        let mut p = good.clone();
        p.insert("no_such_parameter".into(), json!(1));
        assert_eq!(code(&run(&mut engine, id, Value::Object(p))), "invalid_params", "{id}: an unknown parameter");
        for name in good.keys() {
            let mut p = good.clone();
            p.remove(name);
            assert_eq!(code(&run(&mut engine, id, Value::Object(p))), "invalid_params", "{id} without {name}");
        }
        for param in params(&c).iter().filter(|p| p["type"] != "any") {
            let name = param["name"].as_str().unwrap();
            for wrong in [json!(null), json!(1.5), if param["type"] == "bool" { json!("yes") } else { json!(true) }] {
                let mut p = good.clone();
                p.insert(name.into(), wrong.clone());
                let v = run(&mut engine, id, Value::Object(p));
                assert_eq!(code(&v), "invalid_params", "{id}: {name} = {wrong}: {v}");
            }
        }
    }
    assert_eq!(tree(&d), before, "no file changed");
    assert_eq!(run(&mut engine, "session.inspect", json!({})), state, "nor the session");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn the_session_decides_what_a_command_may_do() {
    let t = TempDir::new("catalogue-policy");
    t.file("root/in/a.txt", b"a");
    t.file("outside/secret.txt", b"secret");
    let root = t.path().join("root");
    let args: Vec<std::ffi::OsString> = vec!["--root".into(), root.clone().into(), "--read-root".into(), "./in".into()];
    let (args, _) = AccessArgs::extract(args).unwrap();
    let policy = AccessPolicy::resolve(&args, &root, LaunchKind::Automation).unwrap().unwrap();
    let mut e = Engine::new(Context::automation(std::sync::Arc::new(policy)).unwrap());
    let before = tree(t.path());
    let mut seen = BTreeMap::new();
    for c in commands(&mut e) {
        let (id, scope) = (c["id"].as_str().unwrap().to_owned(), c["scope"].as_str().unwrap().to_owned());
        *seen.entry(scope.clone()).or_insert(0) += 1;
        // Whatever the parameters say: the right ones, none, or ones asking for more rights.
        let mut more = required(&c, "/in");
        more.insert("allow_write".into(), json!(true));
        for p in [Value::Object(required(&c, "/in")), json!({}), Value::Object(more)] {
            let v = run(&mut e, &id, p);
            if c["ui_only"] == true {
                assert_eq!(code(&v), "unsupported_context", "{id}: {v}");
            } else if ["write", "launch", "owner", "config"].contains(&scope.as_str()) {
                assert_eq!(code(&v), "policy_denied", "{id} ({scope}): {v}");
                assert_eq!(c["available"], false, "{id}: and the list says so");
            }
        }
        // Reading: nothing outside the root, however it is named, in any location parameter.
        if ["read", "session"].contains(&scope.as_str()) {
            for param in params(&c).iter().filter(|p| ["location", "locations"].contains(&p["type"].as_str().unwrap())) {
                let name = param["name"].as_str().unwrap();
                for path in
                    ["/../outside/secret.txt", "/in/../../outside", "/outside/secret.txt", t.path().join("outside/secret.txt").to_str().unwrap()]
                {
                    let l = json!({"kind": "local", "path": path});
                    let mut p = required(&c, "/in");
                    p.insert(name.into(), if param["type"] == "locations" { json!([l]) } else { l });
                    let v = run(&mut e, &id, Value::Object(p));
                    assert_eq!(v["status"], "error", "{id}: {name} = {path}: {v}");
                    assert!(!v.to_string().contains(t.path().to_str().unwrap()) || path.starts_with(t.path().to_str().unwrap()), "{id}: {v}");
                }
            }
        }
    }
    for scope in ["session", "read", "write", "launch", "owner", "config", "ui"] {
        assert!(seen.contains_key(scope), "{scope}: {seen:?}");
    }
    assert_eq!(tree(t.path()), before);
}

#[test]
fn any_plausible_request_is_answered_with_a_known_code() {
    let known: Vec<&str> = filecraft_model::ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
    let Setup { t, mut engine } = person();
    let dir = t.path().join("d").to_str().unwrap().to_owned();
    let mut failed = 0;
    for c in commands(&mut engine) {
        let id = c["id"].as_str().unwrap();
        // With what is required, and with everything the command takes.
        for p in [required(&c, &dir), all_params(&c, &dir)] {
            let v = run(&mut engine, id, Value::Object(p));
            assert!(v["request_id"] == "t" && v["schema"] == 1, "{id}: {v}");
            if v["status"] == "ok" {
                assert!(v["error"].is_null() && v["data"].is_object(), "{id}: {v}");
            } else {
                failed += 1;
                assert!(known.contains(&code(&v)) && v["error"]["message"].as_str().is_some_and(|m| !m.is_empty()), "{id}: {v}");
            }
        }
    }
    assert!(failed > 60, "most of these requests name nothing that exists: {failed}");
}

/// The other half of the criterion is a test that runs the command and looks at the result. This
/// finds a command no test names.
#[test]
fn every_command_is_run_by_some_test() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut text = String::new();
    let mut stack = vec![root.join("crates"), root.join("apps"), root.join("tests")];
    while let Some(d) = stack.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                stack.push(p);
            } else if name.ends_with(".rs")
                && p.to_string_lossy().contains("/tests/")
                && !["catalogue.rs", "catalog_policy.rs", "fuzz.rs"].contains(&name.as_str())
            {
                text.push_str(&std::fs::read_to_string(p).unwrap());
            }
        }
    }
    let all = commands(&mut person().engine);
    let missing: Vec<&str> = all.iter().map(|c| c["id"].as_str().unwrap()).filter(|id| !text.contains(&format!("\"{id}\""))).collect();
    assert!(missing.is_empty(), "no test runs {missing:?}");
}
