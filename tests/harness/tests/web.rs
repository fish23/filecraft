//! D-55: the local web server from the shared frontend (GUI and TUI): Alt+W sets it up for the
//! active panel's directory and stops it; one per session; automation cannot start it.

use std::io::{Read, Write};
use std::net::TcpStream;

use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{context, fixture, settle};
use serde_json::json;

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn get(port: u64, path: &str) -> std::io::Result<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port as u16))?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

#[test]
fn alt_w_starts_the_server_and_alt_w_stops_it() {
    let t = TempDir::new("web");
    fixture(t.path());
    std::fs::write(t.path().join("a/index.html"), "HELLO").unwrap();
    let mut fe = Frontend::new(Engine::new(context(t.path()).with_config_dir(t.path().join("config"))));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);

    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(matches!(fe.dialog, Some(Dialog::WebServer { on: [false, false, false], .. })), "{:?}", fe.dialog);
    // Down to "Live reload", Space switches it on.
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Space);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, Some(Dialog::WebInfo), "{:?}", fe.status);
    let status = fe.cmd("serve.status", json!({})).unwrap();
    let port = status["port"].as_u64().unwrap();
    assert!(status["lan_url"].is_null() && fe.web_qr().is_none());
    let page = get(port, "/").unwrap();
    assert!(page.contains("HELLO") && page.contains("<script>"), "{page}");

    // One server per session.
    assert_eq!(fe.cmd("serve.start", json!({})).unwrap_err().code.as_str(), "already_exists");

    key(&mut fe, Mods::NONE, Key::Escape);
    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(fe.web_running().is_none() && fe.dialog.is_none());
    assert!(get(port, "/").is_err(), "the port is closed");
    assert_eq!(fe.cmd("serve.stop", json!({})).unwrap_err().code.as_str(), "not_found");

    // The port is remembered and offered again.
    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(matches!(&fe.dialog, Some(Dialog::WebServer { port: p, .. }) if *p == port.to_string()), "{:?}", fe.dialog);
}
