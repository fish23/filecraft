//! Anonymous HTTPS mounts (SPEC §17.4, D-38): verified TLS (system CAs, or the CA a mount names
//! explicitly), no redirects, no credentials, no prompts. Offline: a local `git http-backend`
//! behind TLS with a test CA.

mod common;

use common::{big_content, read_all, system_git};
use filecraft_git::{ErrorCode, Git, HttpsConfig, Mount, RemoteUrl};
use filecraft_testkit::TempDir;
use filecraft_testkit::git::{GitServer, HttpsServer, TestCa};

struct H {
    tmp: TempDir,
    repo: GitServer,
    ca: TestCa,
    server: HttpsServer,
    git: Git,
}

fn fixture(tag: &str) -> H {
    let tmp = TempDir::new(tag);
    let repo = GitServer::new(&tmp, "src");
    let ca = TestCa::new(&tmp, "a");
    let server = HttpsServer::start(&tmp, "a", tmp.path(), &ca, None);
    let git = Git::new(&system_git(), &tmp.path().join("state")).expect("git");
    H { tmp, repo, ca, server, git }
}

fn trusted(h: &H) -> HttpsConfig {
    HttpsConfig { ca_file: Some(h.ca.ca.clone()) }
}

#[test]
fn a_public_repository_mounts_partially_and_reads_lazily() {
    let h = fixture("git-https");
    let url = RemoteUrl::parse(&h.server.url("src")).expect("url");
    let m = Mount::open_https(&h.git, &trusted(&h), &url, &h.tmp.path().join("cache/m.git")).expect("open over https");
    assert_eq!(m.resolve("main").expect("main").as_str(), h.repo.c1);
    let refs = m.refs().expect("refs");
    assert_eq!(refs.head.as_deref(), Some("refs/heads/main"));
    let root = m.tree(&m.resolve("main").expect("main"), b"").expect("tree");
    let big = root.iter().find(|e| e.name == b"big.bin").expect("big.bin");
    assert_eq!(big.size, None, "partial: no blob downloaded by the clone");
    let before = h.server.requests().len();
    assert_eq!(read_all(m.open_blob(&big.oid).expect("blob")).expect("read"), big_content());
    assert!(h.server.requests().len() > before, "the blob came lazily over HTTPS");
    assert!(!h.tmp.path().join("cache/m.git.ssh_config").exists(), "no SSH configuration for an HTTPS mount");
    let c3 = h.repo.commit_on_main("new.txt", b"new\n");
    m.fetch().expect("fetch");
    assert_eq!(m.resolve("main").expect("main").as_str(), c3);
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "refused too, but Apple's git says it in other words")]
fn an_untrusted_certificate_is_refused_and_leaves_no_cache() {
    let h = fixture("git-https-ca");
    let url = RemoteUrl::parse(&h.server.url("src")).expect("url");
    let dir = h.tmp.path().join("cache/m.git");
    let e = Mount::open_https(&h.git, &HttpsConfig::default(), &url, &dir).expect_err("the test CA is not a system CA");
    assert_eq!(e.code, ErrorCode::CertificateInvalid, "{e}");
    assert_eq!(e.code.as_str(), "certificate_invalid");
    assert!(!dir.exists());
    let other = TestCa::new(&h.tmp, "other");
    let e = Mount::open_https(&h.git, &HttpsConfig { ca_file: Some(other.ca.clone()) }, &url, &dir).expect_err("another CA");
    assert_eq!(e.code, ErrorCode::CertificateInvalid, "{e}");
    let e = Mount::open(&h.git, &common_ssh(&h), &url, &dir).expect_err("open() of an HTTPS address uses the system CAs");
    assert_eq!(e.code, ErrorCode::CertificateInvalid, "{e}");
}

fn common_ssh(h: &H) -> filecraft_git::SshConfig {
    filecraft_git::SshConfig { program: h.repo.ssh.clone(), known_hosts: h.tmp.file("known_hosts", b""), identity_agent: None }
}

#[test]
fn redirects_are_never_followed() {
    let h = fixture("git-https-redirect");
    let target = HttpsServer::start(&h.tmp, "target", h.tmp.path(), &h.ca, None);
    let redirecting = HttpsServer::start(&h.tmp, "redir", h.tmp.path(), &h.ca, Some(&format!("https://127.0.0.1:{}", target.port)));
    let url = RemoteUrl::parse(&redirecting.url("src")).expect("url");
    let e = Mount::open_https(&h.git, &trusted(&h), &url, &h.tmp.path().join("cache/r.git")).expect_err("redirected");
    assert_eq!(e.code, ErrorCode::RedirectRefused, "{e}");
    assert_eq!(e.code.as_str(), "redirect_refused");
    assert!(!redirecting.requests().is_empty(), "the first server was asked");
    assert!(target.requests().is_empty(), "the redirect target was never contacted");
}

#[test]
fn missing_and_private_repositories_fail_at_once_without_prompts() {
    let h = fixture("git-https-missing");
    let e = Mount::open_https(&h.git, &trusted(&h), &RemoteUrl::parse(&h.server.url("nope")).unwrap(), &h.tmp.path().join("cache/n.git"))
        .expect_err("missing");
    assert_eq!(e.code, ErrorCode::NotFound, "{e}");
    let started = std::time::Instant::now();
    let e = Mount::open_https(&h.git, &trusted(&h), &RemoteUrl::parse(&h.server.url("private/src")).unwrap(), &h.tmp.path().join("cache/p.git"))
        .expect_err("private");
    assert_eq!(e.code, ErrorCode::AuthenticationRequired, "{e}");
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "no credential prompt was waited for");
}
