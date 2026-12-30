//! D-55: the local web server from the shared frontend (GUI and TUI): Alt+W sets it up for the
//! active panel's directory and stops it; one per session; automation cannot start it.

use std::io::{Read, Write};
use std::net::TcpStream;

use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_model::{Location, RawPath};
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

#[test]
fn a_directory_inside_an_archive_is_served_from_a_copy_that_goes_away() {
    let t = TempDir::new("web-zip");
    fixture(t.path());
    std::fs::create_dir(t.path().join("a/site")).unwrap();
    std::fs::write(t.path().join("a/site/index.html"), "PACKED").unwrap();
    let ctx = context(t.path()).with_spool_dir(t.path().join("spool"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    let local = |p: &std::path::Path| Location::Local(RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec()));
    let pack = json!({"sources": [local(&t.path().join("a/site")).to_json()], "name": "s.zip", "format": "zip"});
    fe.cmd("archive.pack", pack).unwrap();
    settle(&mut fe);
    let inside = Location::Archive { container: Box::new(local(&t.path().join("b/s.zip"))), entry: RawPath::from_bytes(b"/site".to_vec()) };
    fe.cmd("nav.goto", json!({"location": inside.to_json()})).unwrap();
    settle(&mut fe);

    key(&mut fe, Mods::ALT, Key::Char('w'));
    assert!(matches!(&fe.dialog, Some(Dialog::WebServer { source, .. }) if source == "archive"), "{:?}", fe.dialog);
    key(&mut fe, Mods::NONE, Key::Enter);
    let status = fe.cmd("serve.status", json!({})).unwrap();
    assert_eq!(status["copy"], true, "{status} {:?}", fe.status);
    assert!(get(status["port"].as_u64().unwrap(), "/").unwrap().contains("PACKED"));
    let copies = || std::fs::read_dir(t.path().join("spool/serve")).unwrap().count();
    assert_eq!(copies(), 1);
    fe.cmd("serve.stop", json!({})).unwrap();
    assert_eq!(copies(), 0);
}
