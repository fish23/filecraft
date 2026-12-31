//! ADDON Access Policy, cut AP.A (D-31): AT-FC-AP-01A/01B/01C (parser, fail-fast),
//! AT-FC-AP-02A (matrix §2.1, W => R, prefix siblings), AT-FC-AP-03A (names, traversal),
//! AT-FC-AP-03B (restrictive_root, pending grants). Real filesystem in temporary directories.

use std::ffi::OsString;
use std::path::Path;

use filecraft_engine::access::{Access, AccessArgs, AccessPolicy, LaunchKind, VirtualPath};
use filecraft_testkit::TempDir;

fn os(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

fn extract(a: &[&str]) -> Result<(AccessArgs, Vec<OsString>), String> {
    AccessArgs::extract(os(a)).map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
}

fn policy(cwd: &Path, kind: LaunchKind, a: &[&str]) -> Result<AccessPolicy, String> {
    let (args, rest) = extract(a)?;
    assert!(rest.is_empty(), "test passes only access flags, got rest {rest:?}");
    match AccessPolicy::resolve(&args, cwd, kind) {
        Ok(Some(p)) => Ok(p),
        Ok(None) => Err("<no policy>".into()),
        Err(e) => Err(format!("{}: {}", e.code.as_str(), e.message)),
    }
}

fn v(s: &str) -> VirtualPath {
    VirtualPath::parse(s.as_bytes()).unwrap()
}

fn can(p: &AccessPolicy, a: Access, path: &str) -> bool {
    p.allows(a, &v(path))
}

/// `R`, `W` (implies R) or `-` for a virtual path.
fn rights(p: &AccessPolicy, path: &str) -> &'static str {
    match (can(p, Access::Read, path), can(p, Access::Write, path)) {
        (_, true) => "W",
        (true, false) => "R",
        (false, false) => "-",
    }
}

fn tree() -> TempDir {
    let t = TempDir::new("ap");
    t.dir("src/deep/er");
    t.dir("src2");
    t.dir("output");
    t.dir("data");
    t.dir(".ssh");
    t.file("notes.txt", b"n");
    t
}

// ---------------------------------------------------------------- AT-FC-AP-01A

#[test]
fn dependent_flags_without_root_fail_fast() {
    let t = tree();
    for a in [
        &["--read-root", "./src"][..],
        &["--write-root", "./output"],
        &["--restrictive-root"],
        &["--restrictive-root=false"],
        &["--restrictive-root=0"],
        &["--read-root", ""],
        &["--read-root", "*"],
        &["--write-root=*"],
    ] {
        let (args, _) = extract(a).unwrap();
        let err = AccessPolicy::resolve(&args, t.path(), LaunchKind::Local).err().unwrap_or_else(|| panic!("{a:?} must fail"));
        assert_eq!(err.code.as_str(), "invalid_params", "{a:?}");
        assert!(err.message.contains("--root"), "{a:?}: {}", err.message);
    }
}

#[test]
fn no_access_flags_means_no_policy() {
    let t = tree();
    let (args, rest) = extract(&["--soft", "a", "b"]).unwrap();
    assert!(!args.is_present());
    assert_eq!(rest, os(&["--soft", "a", "b"]));
    assert!(AccessPolicy::resolve(&args, t.path(), LaunchKind::Local).unwrap().is_none());
}

#[test]
fn root_must_be_an_existing_directory() {
    let t = tree();
    let missing = t.path().join("nope");
    let file = t.path().join("notes.txt");
    for (a, why) in [
        (vec!["--root", missing.to_str().unwrap()], "missing"),
        (vec!["--root", file.to_str().unwrap()], "file"),
        (vec!["--root", ""], "empty"),
        (vec!["--root", "*"], "wildcard"),
        (vec!["--root=*"], "wildcard ="),
        (vec!["--root", "../x"], "traversal"),
        (vec!["--root", "src/../src"], "traversal inside"),
    ] {
        let e = policy(t.path(), LaunchKind::Local, &a).unwrap_err();
        assert!(e.starts_with("invalid_params"), "{why}: {e}");
    }
    // Root-only restrictive also needs the root to exist (it always must).
    let e = policy(t.path(), LaunchKind::Local, &["--root", missing.to_str().unwrap(), "--restrictive-root"]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "{e}");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn relative_root_is_relative_to_the_start_directory() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Local, &["--root", "src"]).unwrap();
    assert_eq!(p.root_host(), t.path().join("src"));
    let p = policy(t.path(), LaunchKind::Local, &["--root", "."]).unwrap();
    assert_eq!(p.root_host(), t.path());
    let p = policy(&t.path().join("src"), LaunchKind::Local, &["--root", "/"]).unwrap();
    assert_eq!(p.root_host(), Path::new("/"), "--root / is the Linux root");
}

// ---------------------------------------------------------------- AT-FC-AP-01B

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn multi_value_repeated_and_equals_forms_union() {
    let t = tree();
    let root = t.path().to_str().unwrap();
    let eq_root = format!("--root={root}");
    let forms: [&[&str]; 4] = [
        &["--root", root, "--read-root", "./src", "./data", "--write-root", "./output"],
        &["--root", root, "--read-root", "./src", "--read-root", "./data", "--write-root", "./output"],
        &[&eq_root, "--read-root=./src", "--read-root=./data", "--write-root=./output"],
        &["--write-root", "./output", "--root", root, "--read-root", "./data", "--read-root=./src", "--read-root", "src"],
    ];
    for a in forms {
        let p = policy(t.path(), LaunchKind::Automation, a).unwrap();
        assert_eq!(rights(&p, "/src/deep"), "R", "{a:?}");
        assert_eq!(rights(&p, "/data"), "R", "{a:?}");
        assert_eq!(rights(&p, "/output/x"), "W", "{a:?}");
        assert_eq!(rights(&p, "/src2"), "-", "{a:?}");
        assert_eq!(p.grants(Access::Read).len(), 2, "duplicates removed after normalisation: {a:?}");
    }
}

#[test]
fn values_stop_at_the_next_option_or_double_dash() {
    let (args, rest) = extract(&["--root", "/r", "A", "--read-root", "x", "y", "--soft", "B"]).unwrap();
    assert!(args.is_present());
    assert_eq!(rest, os(&["A", "--soft", "B"]), "--root takes exactly one value, read roots run to the next option");
    let (_, rest) = extract(&["--read-root", "x", "--", "A", "B"]).unwrap();
    assert_eq!(rest, os(&["--", "A", "B"]), "`--` ends the list and stays for the launcher");
    let (_, rest) = extract(&["--", "--root", "x"]).unwrap();
    assert_eq!(rest, os(&["--", "--root", "x"]), "after `--` nothing is an option");
    let (args, rest) = extract(&["--root", "/r", "--read-root=./-name", "--write-root", "./with space"]).unwrap();
    assert!(rest.is_empty());
    assert_eq!(args.read_values(), Some(&os(&["./-name"])[..]));
    assert_eq!(args.write_values(), Some(&os(&["./with space"])[..]));
}

#[test]
fn parser_rejects_ambiguous_forms() {
    for (a, why) in [
        (&["--root", "/a", "--root", "/b"][..], "repeated root"),
        (&["--root", "/a", "--root", "/a"], "repeated identical root"),
        (&["--root"], "root without value"),
        (&["--root", "--soft"], "root followed by an option"),
        (&["--read-root"], "read root without value"),
        (&["--read-root", "--soft"], "read root followed by an option"),
        (&["--write-root", "--"], "write root followed by --"),
        (&["--read-roots", "x"], "typo of a known option"),
        (&["--root-x=1"], "unknown access-like option"),
    ] {
        assert!(extract(a).is_err(), "{why}: {a:?}");
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn special_tokens_do_not_mix() {
    let t = tree();
    let root = t.path().to_str().unwrap();
    for (a, why) in [
        (vec!["--root", root, "--read-root", "*", "./src"], "wildcard with a path"),
        (vec!["--root", root, "--read-root", "", "./src"], "empty with a path"),
        (vec!["--root", root, "--read-root", "*", ""], "two different specials"),
        (vec!["--root", root, "--write-root=*", "--write-root", ""], "two specials across repetitions"),
    ] {
        let e = policy(t.path(), LaunchKind::Local, &a).unwrap_err();
        assert!(e.starts_with("invalid_params"), "{why}: {e}");
    }
    let p = policy(t.path(), LaunchKind::Local, &["--root", root, "--read-root", "*", "--read-root=*"]).unwrap();
    assert_eq!(rights(&p, "/src2"), "R", "the same special token twice is normalised");
}

#[test]
fn json_array_is_not_a_list() {
    let t = tree();
    let root = t.path().to_str().unwrap();
    let e = policy(t.path(), LaunchKind::Local, &["--root", root, "--restrictive-root", "--read-root=[\"./src\",\"./data\"]"]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "a literal that is not an existing path is rejected: {e}");
}

// ---------------------------------------------------------------- AT-FC-AP-01C

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn restrictive_root_boolean_forms() {
    let t = tree();
    let root = t.path().to_str().unwrap();
    for (flag, want) in [
        (Some("--restrictive-root"), true),
        (Some("--restrictive-root=true"), true),
        (Some("--restrictive-root=1"), true),
        (Some("--restrictive-root=false"), false),
        (Some("--restrictive-root=0"), false),
        (None, false),
    ] {
        let mut a = vec!["--root", root];
        a.extend(flag);
        let p = policy(t.path(), LaunchKind::Local, &a).unwrap();
        assert_eq!(p.restrictive(), want, "{flag:?}");
        assert_eq!(p.restrictive_given(), flag.is_some(), "presence is tracked apart from the value: {flag:?}");
    }
    for bad in ["--restrictive-root=yes", "--restrictive-root=2", "--restrictive-root=ture", "--restrictive-root="] {
        assert!(extract(&["--root", "/", bad]).is_err(), "{bad}");
    }
    assert!(extract(&["--restrictive-root", "--restrictive-root=1"]).is_ok(), "identical repetition is accepted");
    assert!(extract(&["--restrictive-root", "--restrictive-root=0"]).is_err(), "conflicting repetition is refused");
    let (_, rest) = extract(&["--restrictive-root", "false"]).unwrap();
    assert_eq!(rest, os(&["false"]), "a separate `false` token is not a boolean value");
}

// ---------------------------------------------------------------- AT-FC-AP-02A

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn matrix_of_section_2_1() {
    let t = tree();
    let root = t.path().to_str().unwrap();
    let r = |kind, extra: &[&str]| {
        let mut a = vec!["--root", root];
        a.extend_from_slice(extra);
        policy(t.path(), kind, &a).unwrap()
    };
    use LaunchKind::{Automation as Mcp, Local};
    // (kind, args, rights at /, /src/deep, /output/x)
    let cases: Vec<(LaunchKind, Vec<&str>, [&str; 3])> = vec![
        (Local, vec![], ["W", "W", "W"]),
        (Local, vec!["--restrictive-root"], ["W", "W", "W"]),
        (Local, vec!["--read-root", "./src"], ["-", "R", "-"]),
        (Local, vec!["--write-root", "./output"], ["-", "-", "W"]),
        (Local, vec!["--read-root", "", "--write-root", ""], ["-", "-", "-"]),
        (Local, vec!["--read-root", "*", "--write-root", ""], ["R", "R", "R"]),
        (Local, vec!["--read-root", "*", "--write-root", "./output"], ["R", "R", "W"]),
        (Local, vec!["--read-root", "", "--write-root", "*"], ["W", "W", "W"]),
        (Local, vec!["--read-root", "*", "--write-root", "*"], ["W", "W", "W"]),
        (Mcp, vec![], ["-", "-", "-"]),
        (Mcp, vec!["--restrictive-root"], ["-", "-", "-"]),
        (Mcp, vec!["--write-root", "*"], ["W", "W", "W"]),
        (Mcp, vec!["--read-root", "*"], ["R", "R", "R"]),
        (Local, vec!["--read-root", "."], ["R", "R", "R"]),
        (Local, vec!["--read-root", "./"], ["R", "R", "R"]),
    ];
    for (kind, extra, want) in cases {
        let p = r(kind, &extra);
        let got = [rights(&p, "/"), rights(&p, "/src/deep"), rights(&p, "/output/x")];
        assert_eq!(got, want, "{kind:?} {extra:?}");
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn write_implies_read_and_subtrees_inherit() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Automation, &["--root", ".", "--write-root", "./output"]).unwrap();
    assert!(can(&p, Access::Read, "/output"), "W => R");
    assert!(can(&p, Access::Read, "/output/a/b/c"));
    assert!(can(&p, Access::Write, "/output/a/b/c"));
    assert!(!can(&p, Access::Read, "/"), "no read on the root itself");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn prefix_sibling_is_not_inside() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Local, &["--root", ".", "--write-root", "./src"]).unwrap();
    assert_eq!(rights(&p, "/src"), "W");
    assert_eq!(rights(&p, "/src2"), "-", "component comparison, not a text prefix");
    assert_eq!(rights(&p, "/src2/x"), "-");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn absolute_grant_must_be_inside_the_root() {
    let t = tree();
    let inside = t.path().join("src");
    let p = policy(t.path(), LaunchKind::Local, &["--root", ".", "--read-root", inside.to_str().unwrap()]).unwrap();
    assert_eq!(rights(&p, "/src"), "R", "an absolute host path inside the root is mapped");
    let outside = TempDir::new("ap-outside");
    let e = policy(t.path(), LaunchKind::Local, &["--root", "src", "--read-root", outside.path().to_str().unwrap()]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "{e}");
    let e = policy(t.path(), LaunchKind::Local, &["--root", "src", "--read-root", t.path().join("src2").to_str().unwrap()]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "sibling with a common prefix: {e}");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn synthetic_ancestors_are_navigable_but_not_readable() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Automation, &["--root", ".", "--read-root", "./src/deep/er"]).unwrap();
    for anc in ["/", "/src", "/src/deep"] {
        assert!(p.navigable(&v(anc)), "{anc} leads to a grant");
        assert!(!can(&p, Access::Read, anc), "{anc}: navigation gives no read");
    }
    assert_eq!(p.visible_children(&v("/")).unwrap(), vec![b"src".to_vec()], "only the authorised branch");
    assert_eq!(p.visible_children(&v("/src")).unwrap(), vec![b"deep".to_vec()]);
    assert!(p.visible_children(&v("/src/deep/er")).is_none(), "a real grant lists for real");
    assert!(!p.navigable(&v("/src2")));
    assert!(!p.navigable(&v("/src/other")));
    assert!(p.navigable(&v("/src/deep/er/x")), "inside the grant");
}

// ---------------------------------------------------------------- AT-FC-AP-03A

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn hidden_and_dotted_names_are_kept() {
    let t = tree();
    t.file("backup..zip", b"z");
    let p = policy(t.path(), LaunchKind::Local, &["--root", ".", "--read-root", ".ssh", "--restrictive-root"]).unwrap();
    assert_eq!(rights(&p, "/.ssh"), "R", "`.ssh` is a name, never trimmed to `ssh`");
    assert_eq!(rights(&p, "/ssh"), "-");
    assert!(VirtualPath::parse(b"/backup..zip").is_ok(), "`..` inside a name is not traversal");
    assert!(VirtualPath::parse(b"/.git/x").is_ok());
}

#[test]
fn traversal_components_are_refused_before_normalisation() {
    let t = tree();
    for g in ["../x", "./src/../src2", "src/..", "..", "/.."] {
        let e = policy(t.path(), LaunchKind::Local, &["--root", ".", "--read-root", g]).unwrap_err();
        assert!(e.starts_with("invalid_params"), "{g}: {e}");
    }
    for g in ["/..", "/a/../b", ".."] {
        assert!(VirtualPath::parse(g.as_bytes()).is_err(), "{g}");
    }
    assert_eq!(v("a//b/./c").to_string(), "/a/b/c", "empty and `.` components are dropped, nothing else");
    assert_eq!(v("/").to_string(), "/");
}

#[test]
fn symlinked_grant_is_refused() {
    let t = tree();
    std::os::unix::fs::symlink(t.path().join("src"), t.path().join("link")).unwrap();
    let e = policy(t.path(), LaunchKind::Local, &["--root", ".", "--read-root", "./link"]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "a grant is never reached through a symlink: {e}");
    let e = policy(t.path(), LaunchKind::Local, &["--root", ".", "--write-root", "./link/new"]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "nor a pending grant below one: {e}");
}

// ---------------------------------------------------------------- AT-FC-AP-03B

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn restrictive_true_needs_existing_directories() {
    let t = tree();
    assert!(policy(t.path(), LaunchKind::Local, &["--root", ".", "--read-root", "./src", "--restrictive-root"]).is_ok());
    for g in ["./missing", "./notes.txt", "./src/missing/deeper"] {
        let e = policy(t.path(), LaunchKind::Local, &["--root", ".", "--write-root", g, "--restrictive-root"]).unwrap_err();
        assert!(e.starts_with("invalid_params"), "{g}: {e}");
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn restrictive_false_keeps_pending_grants() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Automation, &["--root", ".", "--write-root", "./output/new/deeper", "--read-root", "./later"]).unwrap();
    let w = p.grants(Access::Write);
    assert_eq!(w.len(), 1);
    assert!(w[0].pending, "missing grant is pending, not refused");
    assert_eq!(w[0].path.to_string(), "/output/new/deeper");
    assert!(p.grants(Access::Read).iter().any(|g| g.pending && g.path.to_string() == "/later"));
    assert_eq!(p.warnings().len(), 2, "one warning per pending grant: {:?}", p.warnings());
    assert!(can(&p, Access::Write, "/output/new/deeper/x"));
    assert!(!can(&p, Access::Read, "/output"), "pending grant gives nothing on its existing ancestor");
    assert!(!can(&p, Access::Write, "/output/new"), "nor on the missing levels above it");
    assert!(!t.path().join("output/new").exists(), "nothing is created at start (decision 7)");
    assert!(!t.path().join("later").exists());
    let e = policy(t.path(), LaunchKind::Local, &["--root", ".", "--write-root", "./notes.txt/x"]).unwrap_err();
    assert!(e.starts_with("invalid_params"), "a file in the way is not `missing`: {e}");
}

#[test]
fn unreadable_ancestor_is_not_missing() {
    // Root bypasses directory permissions: run as `nobody` (review P6).
    if !filecraft_testkit::unprivileged("unreadable_ancestor_is_not_missing") {
        return;
    }
    let t = tree();
    let locked = t.dir("locked");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let probe = std::fs::read_dir(&locked).is_ok();
    let res = policy(t.path(), LaunchKind::Local, &["--root", ".", "--write-root", "./locked/out"]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!probe, "BLOCKED: this user bypasses directory permissions; run as a non-root user");
    let e = res.unwrap_err();
    assert!(e.starts_with("invalid_params"), "permission denied must not become a pending grant: {e}");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn policy_reports_root_identity_and_json() {
    let t = tree();
    let p = policy(t.path(), LaunchKind::Automation, &["--root", ".", "--read-root", "./src", "--write-root", "./output", "./new"]).unwrap();
    let human = p.to_json(false);
    assert_eq!(human["root"], t.path().to_str().unwrap(), "the local human detail shows the real root");
    assert_eq!(human["restrictive_root"], false);
    assert_eq!(human["read"]["mode"], "paths");
    assert_eq!(human["write"]["paths"].as_array().unwrap().len(), 2);
    assert!(human["write"]["paths"].as_array().unwrap().iter().any(|g| g["path"] == "/new" && g["pending"] == true));
    assert_eq!(human["write_implies_read"], true);
    let mcp = p.to_json(true);
    assert_eq!(mcp["root"], "/", "automation sees the virtual root only");
    assert!(!mcp.to_string().contains(t.path().to_str().unwrap()), "no host path in the redacted form");
}

/// Review B9: the host root is replaced only as a whole path prefix.
#[test]
fn scrubbing_replaces_the_root_only_as_a_whole_path_prefix() {
    use filecraft_engine::access::scrub_root;
    assert_eq!(scrub_root("/srv/srv/a exists", "/srv"), "/srv/a exists", "a virtual path repeating the root text survives");
    assert_eq!(scrub_root("cannot open /srv: busy", "/srv"), "cannot open /: busy");
    assert_eq!(scrub_root("/srvx/a and /srv", "/srv"), "/srvx/a and /", "a longer name is not the root");
    assert_eq!(scrub_root("x/srv/a", "/srv"), "x/srv/a", "not at a path start");
    assert_eq!(scrub_root("\"/srv/a\"", "/srv"), "\"/a\"");
    assert_eq!(scrub_root("anything", "/"), "anything");
}
