//! AT-FC-AP-01A on the real binary: a bad access configuration exits with code 2, a diagnostic on
//! stderr and nothing initialised (no journal, settings or session directory is created).

use std::path::Path;
use std::process::Command;

use filecraft_testkit::TempDir;

fn run(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_filecraft"))
        .args(args)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("run filecraft");
    (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn untouched(home: &Path) {
    let left: Vec<_> = std::fs::read_dir(home).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(left.is_empty(), "nothing may be created before the gate passes: {left:?}");
}

#[test]
fn bad_access_configuration_exits_2_before_anything_starts() {
    let t = TempDir::new("gate");
    let home = t.dir("home");
    let data = t.dir("data");
    let d = data.to_str().unwrap();
    for args in [
        vec!["--read-root", "./src"],
        vec!["--write-root", "*"],
        vec!["--restrictive-root=false"],
        vec!["--restrictive-root=0", "--soft"],
        vec!["--root", "*"],
        vec!["--root", ""],
        vec!["--root", d, "--root", d],
        vec!["--root", d, "--read-root"],
        vec!["--root", d, "--read-roots", "x"],
        vec!["--root", d, "--restrictive-root=yes"],
        vec!["--root", d, "--write-root", "./missing", "--restrictive-root"],
        vec!["--root", d, "--read-root", "../x"],
        vec!["--root", d, "../outside"],
    ] {
        let (code, err) = run(&home, &args);
        assert_eq!(code, Some(2), "{args:?}: {err}");
        assert!(err.contains("invalid_params"), "{args:?}: {err}");
        untouched(&home);
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn valid_restricted_session_passes_the_gate() {
    let t = TempDir::new("gate-ok");
    let home = t.dir("home");
    let data = t.dir("data");
    let (code, err) = run(&home, &["--root", data.to_str().unwrap(), "--write-root", "./out", "--soft", "--exit-after-frames=1"]);
    assert_ne!(code, Some(2), "a valid configuration is not a start-up error: {err}");
    assert!(err.contains("warning: --write-root ./out does not exist yet"), "pending grant warning: {err}");
    assert!(!err.contains("invalid_params") && !err.contains("unsupported_context"), "{err}");
    assert!(!data.join("out").exists(), "nothing is created at start");
    assert!(!home.join("state/filecraft/session.json").exists(), "a restricted session saves no session");
}

/// FC.08 (§5a.8): a sandbox that cannot be opened ends with exit 2 before any interface starts;
/// with an explicit root the base must lie in its readable area (AT-FC-AP-05B, intersection).
#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn bad_sandbox_launches_exit_2() {
    let t = TempDir::new("gate-sandbox");
    let home = t.dir("home");
    let data = t.dir("data");
    let missing = t.path().join("missing");
    let file = t.file("data/f.txt", b"x");
    let outside = t.dir("outside");
    for (args, needle) in [
        (vec!["--tui", "--sandbox", missing.to_str().unwrap()], "not_found"),
        (vec!["--tui", "--sandbox", file.to_str().unwrap()], "not_a_directory"),
        (vec!["--tui", "--sandbox-open", "0123456789abcdef0123456789abcdef"], "not_found"),
        (vec!["--tui", "--root", data.to_str().unwrap(), "--sandbox", outside.to_str().unwrap()], "policy_denied"),
        (vec!["--tui", "--sandbox", data.to_str().unwrap(), "--quota", "1MiB"], "quota"),
        (vec!["--tui", "--review", "0123456789abcdef0123456789abcdef"], "no such sandbox"),
    ] {
        let (code, err) = run(&home, &args);
        assert_eq!(code, Some(2), "{args:?}: {err}");
        assert!(err.contains(needle), "{args:?}: {err}");
    }
    // A sandbox made earlier over `outside` cannot be continued under a root that excludes it.
    let store = filecraft_sandbox::Store::open(&home.join("state/filecraft/sandboxes")).unwrap();
    let raw = filecraft_model::RawPath::from_bytes(outside.as_os_str().as_encoded_bytes().to_vec());
    let id = store.create(&raw, &filecraft_sandbox::CreateOptions::default()).unwrap().id().as_hex();
    let args = ["--tui", "--root", data.to_str().unwrap(), "--sandbox-open", id.as_str()];
    let (code, err) = run(&home, &args);
    assert_eq!(code, Some(2), "{args:?}: {err}");
    assert!(err.contains("policy_denied"), "{args:?}: {err}");
}
