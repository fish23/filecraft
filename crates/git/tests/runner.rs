//! The isolated runner (SPEC §17.2, D-36): exact argv, a fixed environment, configuration only
//! from the command line, an explicit `--git-dir`, a working directory outside every repository.

mod common;

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;

use common::system_git;
use filecraft_git::{ErrorCode, Git, SshConfig};
use filecraft_testkit::TempDir;

fn fake_git(tmp: &TempDir, version_line: &str) -> std::path::PathBuf {
    let p = tmp.file("bin/git", format!("#!/bin/sh\necho '{version_line}'\n").as_bytes());
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    p
}

#[test]
fn a_missing_git_is_git_not_found() {
    let tmp = TempDir::new("git-missing");
    let e = Git::new(&tmp.path().join("no/such/git"), &tmp.path().join("state")).expect_err("missing git");
    assert_eq!(e.code, ErrorCode::GitNotFound);
    assert_eq!(e.code.as_str(), "git_not_found");
}

#[test]
fn git_older_than_2_32_is_refused_and_vendor_suffixes_parse() {
    let tmp = TempDir::new("git-version");
    let e = Git::new(&fake_git(&tmp, "git version 2.31.8"), &tmp.path().join("s1")).expect_err("2.31 is too old");
    assert_eq!(e.code, ErrorCode::GitTooOld);
    assert_eq!(e.code.as_str(), "git_too_old");
    let tmp = TempDir::new("git-version");
    assert_eq!(Git::new(&fake_git(&tmp, "git version 2.32.0"), &tmp.path().join("s2")).expect("2.32").version(), (2, 32, 0));
    let tmp = TempDir::new("git-version");
    assert_eq!(Git::new(&fake_git(&tmp, "git version 2.39.3 (Apple Git-146)"), &tmp.path().join("s3")).expect("apple").version(), (2, 39, 3));
    let tmp = TempDir::new("git-version");
    assert_eq!(Git::new(&fake_git(&tmp, "git version 2.45.1.windows.1"), &tmp.path().join("s4")).expect("windows").version(), (2, 45, 1));
    let tmp = TempDir::new("git-version");
    assert_eq!(Git::new(&fake_git(&tmp, "not git at all"), &tmp.path().join("s5")).expect_err("garbage").code, ErrorCode::GitNotFound);
}

#[test]
fn the_environment_is_exactly_the_allowed_set() {
    let tmp = TempDir::new("git-env");
    let state = tmp.path().join("state");
    let git = Git::new(&system_git(), &state).expect("system git");
    let inv = git.invocation(None, Some(&tmp.path().join("cache/m.git")), &[OsString::from("status")]);
    let mut keys: Vec<String> = inv.env.iter().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "GIT_CEILING_DIRECTORIES",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_SYSTEM",
            "GIT_TERMINAL_PROMPT",
            "HOME",
            "LANG",
            "LC_ALL",
            "PATH",
            "XDG_CONFIG_HOME"
        ],
        "nothing is inherited (cargo sets CARGO_* for this test process, none may reach git)"
    );
    let get = |k: &str| inv.env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).expect(k);
    assert_eq!(get("HOME"), state.join("home").into_os_string());
    assert_eq!(get("XDG_CONFIG_HOME"), state.join("home/.config").into_os_string());
    assert_eq!(get("GIT_CONFIG_GLOBAL"), "/dev/null");
    assert_eq!(get("GIT_CONFIG_SYSTEM"), "/dev/null");
    assert_eq!(get("GIT_CONFIG_NOSYSTEM"), "1");
    assert_eq!(get("GIT_TERMINAL_PROMPT"), "0");
    assert_eq!(get("LANG"), "C");
    assert_eq!(get("LC_ALL"), "C");
    assert_eq!(inv.cwd, state.join("work"));
    assert!(state.join("home").is_dir() && state.join("work").is_dir(), "the private directories exist");
    assert_eq!(std::fs::read_dir(state.join("home")).expect("home").count(), 0, "HOME stays empty");
}

#[test]
fn configuration_comes_only_from_the_command_line() {
    let tmp = TempDir::new("git-args");
    let git = Git::new(&system_git(), &tmp.path().join("state")).expect("system git");
    let git_dir = tmp.path().join("cache/m.git");
    let ssh_config = tmp.path().join("cache/m.git.ssh_config");
    let inv = git.invocation(Some((std::path::Path::new("/usr/bin/ssh"), &ssh_config)), Some(&git_dir), &[OsString::from("fetch")]);
    assert_eq!(inv.program, system_git());
    let args: Vec<String> = inv.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let configs: Vec<&str> = args.windows(2).filter(|w| w[0] == "-c").map(|w| w[1].as_str()).collect();
    for expected in [
        "protocol.allow=never",
        "protocol.ssh.allow=always",
        "credential.helper=",
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "ssh.variant=ssh",
    ] {
        assert!(configs.contains(&expected), "missing -c {expected} in {args:?}");
    }
    let ssh_command = configs.iter().find(|c| c.starts_with("core.sshCommand=")).expect("core.sshCommand");
    assert!(ssh_command.contains(&format!("-F '{}'", ssh_config.display())), "{ssh_command}");
    assert!(args.contains(&format!("--git-dir={}", git_dir.display())), "explicit --git-dir in {args:?}");
    assert_eq!(args.last().map(String::as_str), Some("fetch"), "the subcommand comes after the options");
    let sub = args.iter().position(|a| a == "fetch").expect("subcommand");
    let git_dir_at = args.iter().position(|a| a.starts_with("--git-dir=")).expect("--git-dir");
    assert!(git_dir_at < sub && args.iter().rposition(|a| a == "-c").expect("-c") < sub);
}

#[test]
fn without_ssh_there_is_no_ssh_command_and_without_a_repository_no_git_dir() {
    let tmp = TempDir::new("git-args");
    let git = Git::new(&system_git(), &tmp.path().join("state")).expect("system git");
    let inv = git.invocation(None, None, &[OsString::from("--version")]);
    let args: Vec<String> = inv.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    assert!(!args.iter().any(|a| a.starts_with("core.sshCommand=") || a.starts_with("--git-dir=")), "{args:?}");
    assert!(args.iter().any(|a| a == "protocol.allow=never"));
}

#[test]
fn the_generated_ssh_configuration_is_hardened() {
    let cfg = SshConfig {
        program: "/usr/bin/ssh".into(),
        known_hosts: "/home/u/my keys/known_hosts".into(),
        identity_agent: Some("/run/user/1000/ssh-agent.socket".into()),
    };
    let text = cfg.render().expect("render");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    for expected in [
        "Host *",
        "BatchMode yes",
        "StrictHostKeyChecking yes",
        "UpdateHostKeys no",
        "ForwardAgent no",
        "ForwardX11 no",
        "ClearAllForwardings yes",
        "PermitLocalCommand no",
        "ProxyCommand none",
        "ProxyJump none",
        "ControlMaster no",
        "ControlPath none",
        "UserKnownHostsFile \"/home/u/my keys/known_hosts\"",
        "IdentityAgent \"/run/user/1000/ssh-agent.socket\"",
    ] {
        assert!(lines.contains(&expected), "missing {expected:?} in\n{text}");
    }
    assert!(!lines.iter().any(|l| l.starts_with("Match") || l.starts_with("Include") || l.starts_with("LocalCommand")), "{text}");

    let anonymous = SshConfig { identity_agent: None, ..cfg.clone() }.render().expect("render");
    assert!(anonymous.lines().any(|l| l.trim() == "IdentityAgent none"), "{anonymous}");

    // A quote or a newline would let a path add directives; a relative path would depend on
    // ssh's working directory.
    for bad in ["/home/u/\"x\"/known_hosts", "/home/u/x\ny/known_hosts", "relative/known_hosts"] {
        let e = SshConfig { known_hosts: bad.into(), ..cfg.clone() }.render().expect_err(bad);
        assert_eq!(e.code, ErrorCode::Git, "{bad:?}");
    }
}

#[test]
fn https_invocations_allow_only_https_with_verified_tls_and_no_redirects() {
    let tmp = TempDir::new("git-https-args");
    let git = Git::new(&system_git(), &tmp.path().join("state")).expect("system git");
    let ca = tmp.file("ca.pem", b"");
    for ca_file in [None, Some(ca.as_path())] {
        let inv = git.invocation_https(ca_file, Some(&tmp.path().join("m.git")), &[OsString::from("fetch")]);
        let args: Vec<String> = inv.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let configs: Vec<&str> = args.windows(2).filter(|w| w[0] == "-c").map(|w| w[1].as_str()).collect();
        for expected in [
            "protocol.allow=never",
            "protocol.https.allow=always",
            "http.followRedirects=false",
            "http.sslVerify=true",
            "http.proxy=",
            "credential.helper=",
        ] {
            assert!(configs.contains(&expected), "missing -c {expected} in {args:?}");
        }
        assert!(
            !configs.iter().any(|c| c.starts_with("protocol.ssh.allow") || c.starts_with("core.sshCommand")),
            "no SSH for an HTTPS mount: {args:?}"
        );
        let cainfo: Vec<&&str> = configs.iter().filter(|c| c.starts_with("http.sslCAInfo=")).collect();
        match ca_file {
            None => assert!(cainfo.is_empty(), "the system CAs unless the mount names its own: {args:?}"),
            Some(p) => assert_eq!(cainfo, [&format!("http.sslCAInfo={}", p.display()).as_str()]),
        }
    }
    let ssh = git.invocation(Some((std::path::Path::new("/usr/bin/ssh"), &tmp.path().join("c"))), None, &[OsString::from("fetch")]);
    assert!(!ssh.args.iter().any(|a| a == "protocol.https.allow=always"), "an SSH mount does not allow HTTPS");
}
