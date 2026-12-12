//! FC.10 step 2c: Tree mode in the shared frontend (FC-VIEW-01): a tree of directories from the
//! root to the panel's location, expanded by Right and folded by Left; the highlighted row is
//! always the tab's location, so moving in the tree navigates (one source of truth).
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Frontend, ViewMode};
use filecraft_testkit::TempDir;

fn fe() -> (Frontend, TempDir) {
    let t = TempDir::new("tree-model");
    t.file("a/sub/deep/f.txt", b"x");
    t.dir("a/other");
    t.file("a/file.txt", b"x");
    t.dir("b");
    let mut fe = Frontend::new(Engine::new(Context::desktop().synchronous()));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    fe.pump();
    fe.act(Action::ViewTree);
    (fe, t)
}

fn names(fe: &Frontend) -> Vec<String> {
    fe.tree_rows(0).iter().map(|r| format!("{}{}", "  ".repeat(r.depth), r.name)).collect()
}

fn location(fe: &Frontend) -> String {
    fe.tab(0).location.as_ref().map(|l| l.display()).unwrap_or_default()
}

#[test]
fn the_tree_runs_from_the_root_to_the_location_and_marks_it() {
    let (fe, t) = fe();
    assert_eq!(fe.view_mode[0], ViewMode::Tree);
    let rows = fe.tree_rows(0);
    assert_eq!(rows[0].name, "/");
    assert_eq!(rows[0].depth, 0);
    let current: Vec<_> = rows.iter().filter(|r| r.current).collect();
    assert_eq!(current.len(), 1, "exactly one row is the location");
    assert_eq!(current[0].path.display_lossy(), t.path().join("a").display().to_string());
    assert!(current[0].expandable && !current[0].expanded, "not opened yet");
    let depth = t.path().join("a").components().count() - 1;
    assert_eq!(current[0].depth, depth);
    let here = t.path().join("a");
    for r in rows.iter().filter(|r| here.starts_with(r.path.display_lossy()) && !r.current) {
        assert!(r.expanded, "the ancestor {} is open", r.name);
    }
}

#[test]
fn right_opens_a_directory_left_folds_it_and_then_goes_up() {
    let (mut fe, t) = fe();
    fe.act(Action::TreeExpand);
    let n = names(&fe);
    let at = n.iter().position(|x| x.trim() == "a").expect("the location row");
    let depth = n[at].len() - 1;
    assert_eq!(n[at + 1].trim(), "other", "natural order, directories only: {n:?}");
    assert_eq!(n[at + 2].trim(), "sub");
    assert!(!n.iter().any(|x| x.trim() == "file.txt"), "no files in a tree");
    assert_eq!(n[at + 1].len() - n[at + 1].trim_start().len(), 2 * (depth / 2 + 1), "children are one level deeper");
    fe.act(Action::TreeCollapse);
    assert!(!names(&fe).iter().any(|x| x.trim() == "sub"), "Left folded it");
    assert_eq!(location(&fe), t.path().join("a").display().to_string(), "folding does not move");
    fe.act(Action::TreeCollapse);
    fe.pump();
    assert_eq!(location(&fe), t.path().display().to_string(), "Left on a folded row goes to the parent");
}

#[test]
fn moving_in_the_tree_navigates_and_enter_toggles() {
    let (mut fe, t) = fe();
    fe.act(Action::TreeExpand);
    fe.act(Action::CursorDown);
    fe.pump();
    assert_eq!(location(&fe), t.path().join("a/other").display().to_string());
    fe.act(Action::CursorDown);
    fe.pump();
    assert_eq!(location(&fe), t.path().join("a/sub").display().to_string());
    fe.act(Action::Enter);
    assert!(names(&fe).iter().any(|x| x.trim() == "deep"), "Enter opens the directory under the cursor");
    fe.act(Action::Enter);
    assert!(!names(&fe).iter().any(|x| x.trim() == "deep"), "and folds it again");
    fe.act(Action::CursorUp);
    fe.pump();
    assert_eq!(location(&fe), t.path().join("a/other").display().to_string());
    let rows = fe.tree_rows(0);
    let i = rows.iter().position(|r| r.current).unwrap();
    fe.tree_goto(0, i - 1);
    fe.pump();
    assert_eq!(location(&fe), t.path().join("a").display().to_string(), "a click on a row goes there");
}

#[test]
fn a_restricted_session_keeps_its_list() {
    let t = TempDir::new("tree-restricted");
    t.dir("root/x");
    t.dir("root/y");
    let (access, _) = filecraft_engine::access::AccessArgs::extract(vec!["--root".into(), t.path().join("root").into()]).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&access, t.path(), filecraft_engine::access::LaunchKind::Local).unwrap().unwrap();
    let ctx = Context::desktop().synchronous().with_access(std::sync::Arc::new(policy));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("root"), &t.path().join("root"));
    fe.pump();
    fe.act(Action::ViewTree);
    assert_eq!(fe.view_mode[0], ViewMode::Full, "the tree needs an unrestricted local session");
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("Tree")), "{:?}", fe.status);
}
