//! SSH addresses only (SPEC §17.4): everything else is refused before git ever runs.

use filecraft_git::{ErrorCode, RemoteUrl, Transport};

#[test]
fn ssh_and_scp_addresses_parse() {
    let u = RemoteUrl::parse("ssh://git@example.com/org/repo.git").expect("ssh url");
    assert_eq!((u.user(), u.host(), u.port(), u.path()), (Some("git"), "example.com", None, "/org/repo.git"));
    assert_eq!(u.to_git_arg(), "ssh://git@example.com/org/repo.git");

    let u = RemoteUrl::parse("ssh://example.com:2222/srv/repo").expect("ssh url with port");
    assert_eq!((u.user(), u.host(), u.port(), u.path()), (None, "example.com", Some(2222), "/srv/repo"));
    assert_eq!(u.to_git_arg(), "ssh://example.com:2222/srv/repo");

    let u = RemoteUrl::parse("git@github.com:fish23/filecraft.git").expect("scp form");
    assert_eq!((u.user(), u.host(), u.port(), u.path()), (Some("git"), "github.com", None, "fish23/filecraft.git"));
    assert_eq!(u.to_git_arg(), "git@github.com:fish23/filecraft.git", "the scp form keeps its meaning (relative to the home directory)");

    let u = RemoteUrl::parse("host:repo").expect("scp form without user");
    assert_eq!((u.user(), u.host(), u.path()), (None, "host", "repo"));
}

#[test]
fn other_transports_are_unsupported() {
    for text in [
        "http://example.com/repo.git",
        "file:///tmp/repo",
        "git://example.com/repo.git",
        "ext::sh -c touch% /tmp/x",
        "fd::3",
        "/local/path",
        "./relative",
    ] {
        let e = RemoteUrl::parse(text).expect_err(text);
        assert_eq!(e.code, ErrorCode::UnsupportedTransport, "{text}: {e}");
        assert_eq!(e.code.as_str(), "unsupported_transport");
    }
}

#[test]
fn addresses_that_could_become_options_or_break_quoting_are_invalid() {
    for text in [
        "ssh://-oProxyCommand=touch%20x/repo",
        "-oProxyCommand=touch x:repo",
        "ssh://-user@host/repo",
        "-user@host:repo",
        "host:-repo",
        "ssh://host/-repo",
        "ssh://ho st/repo",
        "ssh://host/re'po",
        "ssh://host/re\npo",
        "ssh://host/re\0po",
        "ssh://host",
        "ssh://host/",
        "host:",
        ":repo",
        "ssh://host:99999/repo",
        "ssh://host:/repo",
        "ssh://host:22x/repo",
        "ssh://@host/repo",
    ] {
        let e = RemoteUrl::parse(text).expect_err(&format!("{text:?}"));
        assert_eq!(e.code, ErrorCode::InvalidUrl, "{text:?}: {e}");
        assert_eq!(e.code.as_str(), "invalid_url");
    }
}

#[test]
fn https_addresses_parse_and_never_carry_credentials() {
    let u = RemoteUrl::parse("https://github.com/fish23/filecraft.git").expect("https");
    assert_eq!((u.transport(), u.user(), u.host(), u.port(), u.path()), (Transport::Https, None, "github.com", None, "/fish23/filecraft.git"));
    assert_eq!(u.to_git_arg(), "https://github.com/fish23/filecraft.git");
    let u = RemoteUrl::parse("https://127.0.0.1:8443/src").expect("https with port");
    assert_eq!((u.host(), u.port()), ("127.0.0.1", Some(8443)));
    assert_eq!(RemoteUrl::parse("ssh://host/repo").expect("ssh").transport(), Transport::Ssh);
    assert_eq!(RemoteUrl::parse("host:repo").expect("scp").transport(), Transport::Ssh);
    for text in [
        "https://user:secret@github.com/x/y",
        "https://token@github.com/x/y",
        "https://github.com/x/y?token=abc",
        "https://github.com/x/y#frag",
        "https://github.com",
        "https://github.com/",
        "https://-host/x",
        "https://ho st/x",
        "https://host:0/x",
        "https://host/a b",
        "https://host/x\ny",
    ] {
        let e = RemoteUrl::parse(text).expect_err(&format!("{text:?}"));
        assert_eq!(e.code, ErrorCode::InvalidUrl, "{text:?}: {e}");
    }
}
