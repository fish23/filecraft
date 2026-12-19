//! FC.10 step 1b: the Change Review model that GUI and TUI draw (FC-SBCR-01/03/04/06/07/08,
//! SB-CR-T01/T03/T04/T06/T07/T08). The model keeps no rows of its own beyond what is shown: the
//! counts, the validation and the journal come from the engine; marks are readable without
//! colour (a glyph per kind) and a deleted file stays visible as a tombstone.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Dialog, Frontend, Mark, ReviewRow};
use filecraft_model::RawPath;
use filecraft_sandbox::{CreateOptions, DiskReserve, Mode, Store, VPath, WriteOptions};
use filecraft_testkit::TempDir;

fn raw(p: &Path) -> RawPath {
    RawPath::from_bytes(p.as_os_str().as_encoded_bytes().to_vec())
}

fn vp(s: &str) -> VPath {
    VPath::parse(s.as_bytes()).unwrap()
}

struct Fx {
    t: TempDir,
    store_dir: PathBuf,
    id: String,
}

impl Fx {
    /// The agent (`test-client 1.2`) created `new.txt` and `docs/extra.md`, wrote and deleted a
    /// scratch file, deleted `old.txt`, renamed `keep` to `kept`, and changed `a.txt`.
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        t.file("base/a.txt", b"alpha");
        t.file("base/old.txt", b"old");
        t.file("base/docs/readme.md", b"# readme");
        t.file("base/keep/x.txt", b"x");
        let store_dir = t.path().join("state");
        let store = Store::open(&store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
        let mut sb = store.create(&raw(&t.path().join("base")), &CreateOptions { quota: 256 << 20, label: Some("night-01".into()) }).unwrap();
        sb.declare_agent("test-client", "1.2").unwrap();
        let w = |sb: &mut filecraft_sandbox::Sandbox, p: &str, d: &[u8]| {
            sb.write_file(&vp(p), &mut &d[..], &WriteOptions { replace: true, ..WriteOptions::default() }).unwrap();
        };
        w(&mut sb, "new.txt", b"new");
        w(&mut sb, "docs/extra.md", b"extra");
        w(&mut sb, "scratch.tmp", b"tmp");
        sb.remove(&vp("scratch.tmp")).unwrap();
        sb.remove(&vp("old.txt")).unwrap();
        sb.rename(&vp("keep"), &vp("kept")).unwrap();
        w(&mut sb, "a.txt", b"alpha changed");
        let id = sb.id().as_hex();
        sb.close().unwrap();
        Fx { t, store_dir, id }
    }

    fn base(&self) -> PathBuf {
        self.t.path().join("base")
    }

    fn store(&self) -> Store {
        Store::open(&self.store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 })
    }

    fn frontend(&self) -> Frontend {
        let ctx = Context::desktop().synchronous().with_sandbox_store(self.store_dir.clone()).with_trash_dir(self.t.path().join("trash"));
        Frontend::new(Engine::new(ctx))
    }

    fn reviewing(&self) -> Frontend {
        let mut f = self.frontend();
        f.open_review(&self.id);
        assert!(f.review().is_some(), "{:?}", f.status);
        f
    }
}

fn row<'a>(rows: &'a [ReviewRow], name: &str) -> &'a ReviewRow {
    rows.iter()
        .find(|r| r.entry.name.to_str() == Some(name))
        .unwrap_or_else(|| panic!("no row {name}: {:?}", rows.iter().map(|r| r.entry.name.display_lossy()).collect::<Vec<_>>()))
}

fn mark(rows: &[ReviewRow], name: &str) -> Option<char> {
    row(rows, name).mark.map(Mark::glyph)
}

#[test]
fn the_header_names_the_sandbox_its_state_quota_and_the_declared_agent() {
    let fx = Fx::new("fr-head");
    let f = fx.reviewing();
    let r = f.review().unwrap();
    assert_eq!(r.id, fx.id);
    let head = f.review_header();
    assert!(head.contains("night-01") && head.contains(&fx.id[..8]), "{head}");
    assert!(head.contains("Agent: test-client 1.2"), "{head}");
    assert!(head.contains("declared"), "the agent's identity is shown as declared, not verified: {head}");
    assert!(head.contains("ORIGINAL") && head.contains("SANDBOX"), "never confusable with LIVE: {head}");
    assert!(r.quota > 0 && r.used > 0 && r.used < r.quota);
}

#[test]
fn marks_are_glyphs_and_a_deleted_file_stays_as_a_tombstone() {
    let fx = Fx::new("fr-marks");
    let f = fx.reviewing();
    let sandbox = f.review_rows(1);
    assert_eq!(mark(&sandbox, "new.txt"), Some('+'));
    assert_eq!(mark(&sandbox, "a.txt"), Some('M'));
    assert_eq!(mark(&sandbox, "kept"), Some('R'));
    assert_eq!(row(&sandbox, "kept").from.as_deref(), Some("keep"), "the original path of a rename comes from the journal identity");
    let tomb = row(&sandbox, "old.txt");
    assert!(tomb.tombstone && tomb.mark == Some(Mark::Deleted), "a tombstone replaces the deleted file");
    assert_eq!(mark(&sandbox, "docs"), None, "a directory with changes inside is not itself changed");
    assert!(row(&sandbox, "docs").inside);
    assert!(sandbox.iter().all(|r| r.entry.name.to_str() != Some("scratch.tmp")), "create then delete cancels");
    let original = f.review_rows(0);
    assert_eq!(mark(&original, "old.txt"), Some('D'));
    assert_eq!(mark(&original, "keep"), Some('R'));
    assert_eq!(row(&original, "keep").to.as_deref(), Some("kept"));
    assert_eq!(mark(&original, "a.txt"), Some('M'));
    assert!(original.iter().all(|r| r.entry.name.to_str() != Some("new.txt")), "created files are not in the original");
    let glyphs: Vec<char> = [Mark::Created, Mark::Modified, Mark::Renamed, Mark::Deleted, Mark::Conflict].iter().map(|m| m.glyph()).collect();
    assert_eq!(glyphs, ['+', 'M', 'R', 'D', '!']);
}

#[test]
fn counts_and_the_filter_come_from_the_engine_not_from_the_visible_rows() {
    let fx = Fx::new("fr-count");
    let mut f = fx.reviewing();
    let c = f.review().unwrap().counts;
    assert_eq!((c.created, c.modified, c.renamed, c.deleted), (2, 1, 1, 1), "{c:?}");
    assert_eq!(c.total, 5);
    f.review_filter_toggle();
    assert_eq!(f.review().unwrap().filter, "changes");
    let rows = f.review_rows(1);
    let names: Vec<String> = rows.iter().map(|r| r.entry.name.display_lossy()).collect();
    assert!(names.contains(&"new.txt".to_owned()) && names.contains(&"docs".to_owned()), "a directory with changes inside stays: {names:?}");
    assert!(!names.contains(&"scratch.tmp".to_owned()));
    f.cmd("nav.goto", serde_json::json!({"target": {"panel": "right"}, "location": {"kind": "sandbox", "id": fx.id, "rel": "docs"}})).unwrap();
    let docs = f.review_rows(1);
    assert_eq!(docs.iter().map(|r| r.entry.name.display_lossy()).collect::<Vec<_>>(), ["extra.md"], "readme.md is unchanged: hidden by Changes only");
    assert_eq!(f.review().unwrap().counts.total, 5, "the counts do not follow the viewport");
    f.review_filter_toggle();
    assert_eq!(f.review_rows(1).len(), 2);
}

#[test]
fn the_journal_is_the_history_and_the_diff_is_the_result() {
    let fx = Fx::new("fr-journal");
    let mut f = fx.reviewing();
    assert!(f.review().unwrap().journal.is_none());
    f.review_journal_toggle();
    let j = f.review().unwrap().journal.as_ref().expect("the journal is open");
    assert!(j.total > f.review().unwrap().counts.total as u64, "scratch.tmp was created and deleted: it is history only ({} records)", j.total);
    assert_eq!(j.records.len() as u64, j.total.min(200));
    f.review_journal_toggle();
    assert!(f.review().unwrap().journal.is_none());
}

#[test]
fn validate_is_stale_after_the_agent_writes_and_commit_needs_a_fresh_one() {
    let fx = Fx::new("fr-stale");
    let mut f = fx.reviewing();
    f.review_validate();
    let v = f.review().unwrap().validation.clone().expect("validated");
    assert!(v.ok && !v.stale, "{v:?}");
    let mut late = fx.store().open_sandbox(fx.id.parse_id(), Mode::Write).unwrap();
    late.write_file(&vp("late.txt"), &mut &b"late"[..], &WriteOptions::default()).unwrap();
    late.close().unwrap();
    f.tick();
    f.refresh_review();
    assert!(f.review().unwrap().validation.as_ref().unwrap().stale, "a later generation makes the validation stale");
    let before = std::fs::read_dir(fx.base()).unwrap().count();
    f.review_ask(true);
    assert!(f.dialog.is_none(), "no commit dialog on a stale validation");
    assert!(f.status.as_deref().unwrap_or("").contains("Validate"), "{:?}", f.status);
    assert_eq!(std::fs::read_dir(fx.base()).unwrap().count(), before);
}

#[test]
fn commit_needs_the_typed_id_and_ends_the_review_with_the_old_panels_back() {
    let fx = Fx::new("fr-commit");
    let mut f = fx.frontend();
    f.open_locations(&filecraft_model::Location::Local(raw(&fx.base().join("docs"))), &filecraft_model::Location::Local(raw(fx.t.path())));
    f.open_review(&fx.id);
    f.review_validate();
    f.review_ask(true);
    let Some(Dialog::ReviewConfirm { commit, .. }) = &f.dialog else { panic!("{:?}", f.dialog) };
    assert!(*commit);
    if let Some(Dialog::ReviewConfirm { typed, .. }) = &mut f.dialog {
        typed.push_str("wrong");
    }
    f.confirm_dialog();
    assert!(f.review().is_some() && fx.base().join("old.txt").exists(), "a wrong confirmation changes nothing");
    if let Some(Dialog::ReviewConfirm { typed, .. }) = &mut f.dialog {
        *typed = fx.id.clone();
    }
    f.confirm_dialog();
    assert!(f.review().is_none(), "{:?}", f.status);
    assert!(fx.base().join("new.txt").exists() && !fx.base().join("old.txt").exists() && fx.base().join("kept/x.txt").exists());
    assert_eq!(f.tab(0).location.as_ref().map(|l| l.display()), Some(fx.base().join("docs").display().to_string()), "the earlier panels are back");
}

#[test]
fn discard_asks_for_the_id_too_and_leaves_the_base() {
    let fx = Fx::new("fr-discard");
    let mut f = fx.reviewing();
    f.review_ask(false);
    let Some(Dialog::ReviewConfirm { commit, .. }) = &f.dialog else { panic!("{:?}", f.dialog) };
    assert!(!*commit);
    if let Some(Dialog::ReviewConfirm { typed, .. }) = &mut f.dialog {
        *typed = fx.id.clone();
    }
    f.confirm_dialog();
    assert!(f.review().is_none());
    assert!(fx.base().join("old.txt").exists() && !fx.base().join("new.txt").exists());
}

#[test]
fn a_working_agent_keeps_the_review_waiting_until_it_is_done() {
    let fx = Fx::new("fr-wait");
    let writer = fx.store().open_sandbox(fx.id.parse_id(), Mode::Write).unwrap();
    let mut f = fx.frontend();
    f.open_review(&fx.id);
    assert!(f.review().is_none());
    assert_eq!(f.review_waiting(), Some(fx.id.as_str()), "the UI says it waits; it never forces the agent");
    drop(writer);
    f.tick();
    assert!(f.review().is_some(), "{:?}", f.status);
    assert_eq!(f.review_waiting(), None);
    f.review_close();
    assert!(f.review().is_none());
}

trait ParseId {
    fn parse_id(&self) -> filecraft_model::SandboxId;
}

impl ParseId for String {
    fn parse_id(&self) -> filecraft_model::SandboxId {
        filecraft_model::SandboxId::parse(self).unwrap()
    }
}

/// FC-SBCR-09: a window or terminal stays alive while a large sandbox is read and compared.
#[test]
fn a_live_frontend_opens_and_compares_in_the_background() {
    let fx = Fx::new("review-async");
    let ctx = Context::desktop().with_sandbox_store(fx.store_dir.clone()).with_trash_dir(fx.t.path().join("trash"));
    let mut f = Frontend::new(Engine::new(ctx));
    let wait = |f: &mut Frontend| {
        let start = std::time::Instant::now();
        while f.busy() {
            f.pump();
            f.tick();
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    f.open_review(&fx.id);
    assert!(f.review().is_none() && f.review_opening() && f.busy(), "the call came back at once");
    while f.review().is_none() {
        f.pump();
    }
    let r = f.review().unwrap();
    assert!(r.loading() || r.counts.total == 5);
    wait(&mut f);
    let c = f.review().unwrap().counts;
    assert_eq!((c.created, c.modified, c.renamed, c.deleted), (2, 1, 1, 1));
    assert!(f.review_rows(1).iter().any(|r| r.tombstone && r.entry.name.display_lossy() == "old.txt"));

    // Closed while it is being opened again, and a sandbox that is not there.
    f.review_close();
    f.open_review("00000000000000000000000000000000");
    wait(&mut f);
    assert!(f.review().is_none() && f.status.is_some());
}
