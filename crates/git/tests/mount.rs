//! Git mount cache (SPEC §17.4): partial clone over SSH only through the generated
//! configuration, refs, revisions, trees with raw names, streamed and lazily fetched blobs.

mod common;

use common::{Fixture, LATIN1_NAME, SshMode, big_content, fixture_git, oid, read_all};
use filecraft_git::{EntryKind, ErrorCode, Mount, Oid, RefKind};

#[test]
fn the_clone_is_partial_and_ssh_gets_only_the_generated_configuration() {
    let f = Fixture::new("git-clone");
    let m = f.open("m");
    assert!(m.git_dir().join("HEAD").is_file(), "a bare repository");
    let calls = f.ssh_calls();
    assert_eq!(calls.len(), 1, "one connection for the clone: {calls:?}");
    let cfg = format!("{}.ssh_config", m.git_dir().display());
    assert!(calls[0].starts_with(&format!("-F {cfg} ")), "{calls:?}");
    assert!(calls[0].contains("fakehost") && calls[0].contains("git-upload-pack"), "{calls:?}");
    assert!(!calls[0].split(' ').any(|a| a == "-G"), "no `ssh -G`: {calls:?}");
    let text = std::fs::read_to_string(&cfg).expect("generated configuration next to the cache");
    assert!(text.lines().any(|l| l.trim() == "StrictHostKeyChecking yes"), "{text}");
    let objects = fixture_git(m.git_dir(), &["--git-dir=.", "count-objects", "-v"]);
    assert!(objects.lines().any(|l| l == "count: 0"), "{objects}");
    let blobs = fixture_git(m.git_dir(), &["--git-dir=.", "cat-file", "--batch-all-objects", "--batch-check=%(objecttype)"]);
    assert!(!blobs.lines().any(|t| t == "blob"), "no blob is downloaded by the clone: {blobs}");
}

#[test]
fn a_poisoned_repository_around_the_cache_changes_nothing() {
    let f = Fixture::new("git-poison");
    // The cache root sits inside someone's working tree whose config would run a command.
    fixture_git(&f.cache_root, &["init", "-q"]);
    let pwned = f.tmp.path().join("PWNED");
    fixture_git(&f.cache_root, &["config", "core.sshCommand", &format!("touch {}", pwned.display())]);
    fixture_git(&f.cache_root, &["config", "credential.helper", &format!("!touch {}", pwned.display())]);
    let m = f.open("inside");
    m.fetch().expect("fetch");
    let tree = m.tree(&oid("main", &m), b"").expect("tree");
    assert!(!tree.is_empty());
    assert!(!pwned.exists(), "the surrounding repository's configuration was never read");
    assert_eq!(f.ssh_calls().len(), 2, "clone and fetch went through the fake ssh");
}

#[test]
fn refs_list_branches_and_peeled_tags_with_the_default_branch() {
    let f = Fixture::new("git-refs");
    let m = f.open("m");
    let refs = m.refs().expect("refs");
    assert_eq!(refs.head.as_deref(), Some("refs/heads/main"));
    let find = |name: &str| refs.list.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("{name} in {refs:?}"));
    assert_eq!((find("refs/heads/main").kind, find("refs/heads/main").commit.as_str()), (RefKind::Branch, f.c1.as_str()));
    assert_eq!((find("refs/heads/dev").kind, find("refs/heads/dev").commit.as_str()), (RefKind::Branch, f.c2.as_str()));
    assert_eq!((find("refs/tags/v1").kind, find("refs/tags/v1").commit.as_str()), (RefKind::Tag, f.c1.as_str()), "annotated tag peeled");
    assert_eq!((find("refs/tags/light").kind, find("refs/tags/light").commit.as_str()), (RefKind::Tag, f.c1.as_str()));
    assert_eq!(refs.list.len(), 4, "{refs:?}");
}

#[test]
fn revisions_are_names_from_the_list_or_hexadecimal_ids_and_nothing_else() {
    let f = Fixture::new("git-resolve");
    let m = f.open("m");
    for (rev, want) in [
        ("main", &f.c1),
        ("dev", &f.c2),
        ("v1", &f.c1),
        ("light", &f.c1),
        ("refs/heads/dev", &f.c2),
        ("refs/tags/v1", &f.c1),
        (f.c2.as_str(), &f.c2),
        (&f.c2[..8], &f.c2),
        (&f.c2.to_uppercase()[..12], &f.c2),
    ] {
        assert_eq!(m.resolve(rev).unwrap_or_else(|e| panic!("{rev}: {e}")).as_str(), want, "{rev}");
    }
    for rev in ["-x", "--output=/tmp/x", "main~1", "main^", "HEAD@{0}", "main:big.bin", "@", "", "abc", "nonexistent", "dev..main"] {
        let e = m.resolve(rev).expect_err(rev);
        assert_eq!(e.code, ErrorCode::InvalidRevision, "{rev:?}: {e}");
        assert_eq!(e.code.as_str(), "invalid_revision");
    }
    let e = m.resolve("deadbeef").expect_err("unknown id");
    assert_eq!(e.code, ErrorCode::NotFound, "{e}");
    assert_eq!(e.code.as_str(), "not_found");
    let blob = m.tree(&oid("main", &m), b"").expect("tree").into_iter().find(|e| e.name == b"big.bin").expect("big.bin");
    assert_eq!(m.resolve(blob.oid.as_str()).expect_err("a blob is not a commit").code, ErrorCode::NotFound);
}

#[test]
fn trees_keep_raw_names_kinds_and_sizes() {
    let f = Fixture::new("git-tree");
    let m = f.open("m");
    let c1 = oid("main", &m);
    let root = m.tree(&c1, b"").expect("root");
    let get = |name: &[u8]| root.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{} in {root:?}", String::from_utf8_lossy(name)));
    // A partial clone has no blobs yet: kinds are known, sizes only once a blob is in the cache
    // (listing never reaches the network).
    assert_eq!((get(b"big.bin").kind, get(b"big.bin").size), (EntryKind::File, None));
    assert_eq!((get(b"run.sh").kind, get(b"run.sh").size), (EntryKind::Executable, None));
    assert_eq!((get(b"link").kind, get(b"link").size), (EntryKind::Symlink, None));
    assert_eq!((get(b"d").kind, get(b"d").size), (EntryKind::Dir, None));
    assert_eq!((get(b"sub").kind, get(b"sub").size), (EntryKind::Submodule, None));
    assert_eq!(get(LATIN1_NAME).kind, EntryKind::File, "non-UTF-8 name kept as bytes");
    assert_eq!(f.ssh_calls().len(), 1, "listing made no connection");
    for (name, size) in [(&b"big.bin"[..], 300_000), (b"run.sh", 19), (b"link", 7), (LATIN1_NAME, 7)] {
        read_all(m.open_blob(&get(name).oid).expect("open")).expect("read");
        let again = m.tree(&c1, b"").expect("root again");
        assert_eq!(again.iter().find(|e| e.name == name).expect("entry").size, Some(size), "{}", String::from_utf8_lossy(name));
    }
    assert_eq!(root.len(), 6, "{root:?}");
    assert!(!root.iter().any(|e| e.name == b"dev.txt"), "dev.txt only exists on dev");

    let d = m.tree(&c1, b"d").expect("d");
    assert_eq!(d.iter().map(|e| e.name.clone()).collect::<Vec<_>>(), vec![b"a.txt".to_vec()]);
    assert_eq!(m.tree(&c1, b"d/").expect("trailing slash").len(), 1);
    assert_eq!(m.tree(&oid("dev", &m), b"").expect("dev").len(), 7);

    for missing in [&b"nope"[..], b"big.bin", b"d/nope", b"sub", b"../src"] {
        let e = m.tree(&c1, missing).expect_err(&String::from_utf8_lossy(missing));
        assert_eq!(e.code, ErrorCode::NotFound, "{}: {e}", String::from_utf8_lossy(missing));
    }
}

#[test]
fn blobs_stream_exactly_and_arrive_lazily_once() {
    let f = Fixture::new("git-blob");
    let m = f.open("m");
    let root = m.tree(&oid("main", &m), b"").expect("root");
    let entry = |name: &[u8]| root.iter().find(|e| e.name == name).expect("entry").oid.clone();
    assert_eq!(f.ssh_calls().len(), 1);
    assert_eq!(read_all(m.open_blob(&entry(b"big.bin")).expect("open")).expect("read"), big_content());
    assert_eq!(f.ssh_calls().len(), 2, "the missing blob came with one lazy fetch");
    assert_eq!(read_all(m.open_blob(&entry(b"big.bin")).expect("open again")).expect("read again"), big_content());
    assert_eq!(f.ssh_calls().len(), 2, "a cached blob needs no connection");
    assert_eq!(read_all(m.open_blob(&entry(b"link")).expect("link")).expect("read link"), b"d/a.txt", "a symlink's blob is its target");
    let gone = Oid::parse("0123456789012345678901234567890123456789").expect("valid id");
    match m.open_blob(&gone) {
        Err(e) => assert_eq!(e.code, ErrorCode::NotFound, "{e}"),
        Ok(b) => assert!(read_all(b).is_err(), "reading a blob that does not exist fails"),
    }
    for bad in ["", "xyz", "0123", "-123456789012345678901234567890123456789", "01234567890123456789012345678901234567890"] {
        assert_eq!(Oid::parse(bad).expect_err(bad).code, ErrorCode::InvalidRevision, "{bad:?}");
    }
}

#[test]
fn fetch_brings_new_commits_and_a_second_open_reuses_the_cache() {
    let f = Fixture::new("git-fetch");
    let m = f.open("m");
    let c3 = f.commit_on_main("new.txt", b"new\n");
    assert_eq!(m.resolve("main").expect("main").as_str(), f.c1, "nothing changes without a fetch");
    m.fetch().expect("fetch");
    assert_eq!(m.resolve("main").expect("main").as_str(), c3);
    fixture_git(&f.src, &["branch", "-q", "-D", "dev"]);
    m.fetch().expect("fetch after a deleted branch");
    assert!(m.refs().expect("refs").list.iter().all(|r| r.name != "refs/heads/dev"), "deleted branches are pruned");
    let again = f.open("m");
    assert_eq!(again.resolve("main").expect("main").as_str(), c3);
    let calls = f.ssh_calls();
    assert_eq!(calls.len(), 4, "clone, fetch, fetch, and the second open fetched instead of cloning: {calls:?}");
}

#[test]
fn ssh_failures_become_structured_errors_and_leave_no_half_cache() {
    for (mode, code) in [
        (SshMode::HostKeyUnknown, ErrorCode::HostKeyUnknown),
        (SshMode::HostKeyChanged, ErrorCode::HostKeyChanged),
        (SshMode::Denied, ErrorCode::AuthenticationRequired),
    ] {
        let f = Fixture::new("git-ssh-fail");
        f.set_mode(mode);
        let e = Mount::open(&f.git, &f.ssh, &f.url(), &f.git_dir("m")).expect_err("ssh fails");
        assert_eq!(e.code, code, "{e}");
        assert!(!f.git_dir("m").exists(), "no half clone stays behind");
        f.set_mode(SshMode::Serve);
        assert!(Mount::open(&f.git, &f.ssh, &f.url(), &f.git_dir("m")).is_ok(), "a later attempt clones normally");
    }
    assert_eq!(ErrorCode::HostKeyUnknown.as_str(), "host_key_unknown");
    assert_eq!(ErrorCode::HostKeyChanged.as_str(), "host_key_changed");
    assert_eq!(ErrorCode::AuthenticationRequired.as_str(), "authentication_required");
}

#[test]
fn paths_with_spaces_and_quotes_survive_the_ssh_command() {
    let f = Fixture::with_dirs("git-quote", "st ate 'q'", "ca che \"x\" 'y' $(touch PWNED)");
    let m = f.open("m");
    assert_eq!(m.resolve("main").expect("main").as_str(), f.c1);
    assert!(!f.tmp.path().join("PWNED").exists() && !f.git.state_dir().join("work/PWNED").exists(), "nothing in a path was executed");
    assert_eq!(f.ssh_calls().len(), 1);
}

#[test]
fn prefetch_brings_many_blobs_in_one_connection_and_skips_cached_ones() {
    let f = Fixture::new("git-prefetch");
    let m = f.open("m");
    let c1 = oid("main", &m);
    let top = m.missing_blobs(&c1, b"", false).expect("missing in the root");
    assert_eq!(top.len(), 4, "big.bin, run.sh, link and the latin1 file; not d/a.txt");
    assert_eq!(m.missing_blobs(&c1, b"", true).expect("recursive").len(), 5, "with d/a.txt");
    assert_eq!(m.missing_blobs(&c1, b"d", true).expect("d").len(), 1);
    assert_eq!(f.ssh_calls().len(), 1, "finding what is missing makes no connection");
    assert_eq!(m.prefetch(&top).expect("prefetch"), 4);
    assert_eq!(f.ssh_calls().len(), 2, "clone + one connection for all four blobs");
    assert!(m.tree(&c1, b"").expect("root").iter().filter(|e| e.size.is_some()).count() == 4, "sizes are known now");
    assert_eq!(m.missing_blobs(&c1, b"", false).expect("again"), Vec::<Oid>::new(), "nothing is missing any more");
    assert_eq!(m.prefetch(&[]).expect("empty"), 0);
    assert_eq!(f.ssh_calls().len(), 2, "no connection when nothing is missing");
    assert!(!read_all(m.open_blob(&top[0]).expect("open")).expect("read").is_empty());
    assert_eq!(f.ssh_calls().len(), 2, "a prefetched blob is read without a connection");
    assert_eq!(m.missing_blobs(&c1, b"nope", true).expect_err("missing path").code, ErrorCode::NotFound);
}
