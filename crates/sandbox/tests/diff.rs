//! SB-T06 (FC-SB-06, §5a.6): the diff of a sandbox is the result against the base, computed from
//! the index — create→delete cancels, chains of renames compose, a renamed directory is one
//! change, a removed directory is one change — and it is not the journal (history).
#![cfg(target_os = "linux")]

mod common;

use common::{create, fixture, overwrite, v, write};
use filecraft_model::EntryKind;
use filecraft_sandbox::{ChangeKind, Counts, Filter, Mode, Sandbox, VPath};

fn text(p: &Option<VPath>) -> String {
    p.as_ref().map_or("-".into(), |p| String::from_utf8_lossy(p.as_bytes()).into_owned())
}

/// `kind from→to` for every change, in the diff's order.
fn changes(sb: &Sandbox) -> Vec<String> {
    let page = sb.diff(Filter::Changes, 0, 10_000).unwrap();
    assert_eq!(page.total as usize, page.items.len());
    page.items.iter().map(|c| format!("{} {}→{}", c.kind.as_str(), text(&c.from), text(&c.to))).collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn a_new_sandbox_has_no_changes_and_all_lists_the_base_unchanged() {
    let fx = fixture("sbd-fresh");
    let sb = create(&fx);
    assert!(changes(&sb).is_empty());
    let all = sb.diff(Filter::All, 0, 10_000).unwrap();
    assert_eq!(all.counts, Counts { unchanged: 8, ..Counts::default() }, "{:?}", all.items);
    let mut paths: Vec<String> = all.items.iter().map(|c| text(&c.to)).collect();
    paths.sort();
    assert_eq!(paths, ["a-link.txt", "a.txt", "docs", "docs/deep", "docs/deep/x.bin", "docs/readme.md", "empty", "keep.txt"]);
    assert!(all.items.iter().all(|c| c.kind == ChangeKind::Unchanged && c.from.is_none()));
    let x = all.items.iter().find(|c| text(&c.to) == "docs/deep/x.bin").unwrap();
    assert_eq!((x.entry_kind, x.size_before, x.size_after), (EntryKind::File, Some(3000), Some(3000)));
}

#[test]
fn every_kind_of_change_once() {
    let fx = fixture("sbd-kinds");
    let mut sb = create(&fx);
    write(&mut sb, "new.txt", b"new");
    sb.create_dir(&v("made")).unwrap();
    write(&mut sb, "made/inner.txt", b"inner");
    overwrite(&mut sb, "keep.txt", b"kept and changed");
    sb.remove(&v("a-link.txt")).unwrap();
    sb.remove(&v("empty")).unwrap();
    sb.rename(&v("a.txt"), &v("made/a.txt")).unwrap();
    sb.rename(&v("docs"), &v("documents")).unwrap();
    assert_eq!(
        sorted(changes(&sb)),
        [
            "created -→made",
            "created -→made/inner.txt",
            "created -→new.txt",
            "deleted a-link.txt→-",
            "deleted empty→-",
            "modified -→keep.txt",
            "renamed a.txt→made/a.txt",
            "renamed docs→documents",
        ]
    );
    let page = sb.diff(Filter::Changes, 0, 100).unwrap();
    assert_eq!(page.counts, Counts { created: 3, modified: 1, renamed: 2, deleted: 2, unchanged: 0 });
    let keep = page.items.iter().find(|c| c.kind == ChangeKind::Modified).unwrap();
    assert_eq!((keep.size_before, keep.size_after, keep.entry_kind), (Some(4), Some(16), EntryKind::File));
    let docs = page.items.iter().find(|c| text(&c.to) == "documents").unwrap();
    assert_eq!(docs.entry_kind, EntryKind::Dir);
    let gone = page.items.iter().find(|c| text(&c.from) == "a-link.txt").unwrap();
    assert_eq!((gone.entry_kind, gone.size_before, gone.size_after), (EntryKind::File, Some(5), None));
    // The renamed directory's content is not listed change by change; unchanged entries count.
    let all = sb.diff(Filter::All, 0, 10_000).unwrap();
    assert_eq!(all.counts.changes(), 8);
    assert!(all.items.iter().any(|c| c.kind == ChangeKind::Unchanged && text(&c.to) == "documents/deep/x.bin"));
    assert_eq!(all.total, all.counts.changes() + all.counts.unchanged);
}

#[test]
fn create_then_delete_cancels() {
    let fx = fixture("sbd-cancel");
    let mut sb = create(&fx);
    write(&mut sb, "tmp.txt", b"short-lived");
    sb.remove(&v("tmp.txt")).unwrap();
    sb.create_dir(&v("n")).unwrap();
    write(&mut sb, "n/x", b"x");
    sb.rename(&v("n"), &v("m")).unwrap();
    sb.remove(&v("m")).unwrap();
    assert!(changes(&sb).is_empty(), "{:?}", changes(&sb));
    assert!(sb.generation() >= 6, "the journal keeps the history");
    assert_eq!(sb.journal(0, 100).unwrap().0, sb.generation(), "journal ≠ diff");
}

#[test]
fn chains_of_renames_compose() {
    let fx = fixture("sbd-chain");
    let mut sb = create(&fx);
    sb.rename(&v("a.txt"), &v("b.txt")).unwrap();
    sb.rename(&v("b.txt"), &v("c.txt")).unwrap();
    sb.rename(&v("keep.txt"), &v("k2")).unwrap();
    sb.rename(&v("k2"), &v("keep.txt")).unwrap();
    sb.rename(&v("docs"), &v("d2")).unwrap();
    sb.rename(&v("d2/readme.md"), &v("r.md")).unwrap();
    sb.rename(&v("d2"), &v("d3")).unwrap();
    assert_eq!(sorted(changes(&sb)), ["renamed a.txt→c.txt", "renamed docs/readme.md→r.md", "renamed docs→d3"]);
}

#[test]
fn modified_inside_a_renamed_directory_names_its_base_path() {
    let fx = fixture("sbd-modmoved");
    let mut sb = create(&fx);
    sb.rename(&v("docs"), &v("d2")).unwrap();
    overwrite(&mut sb, "d2/readme.md", b"# changed");
    let page = sb.diff(Filter::Changes, 0, 100).unwrap();
    let m = page.items.iter().find(|c| c.kind == ChangeKind::Modified).unwrap();
    assert_eq!((text(&m.from), text(&m.to)), ("docs/readme.md".to_owned(), "d2/readme.md".to_owned()));
    assert_eq!(page.counts, Counts { renamed: 1, modified: 1, ..Counts::default() });
}

#[test]
fn replacing_and_swapping() {
    let fx = fixture("sbd-replace");
    let mut sb = create(&fx);
    // Removed and written again: the same place, new content.
    sb.remove(&v("a.txt")).unwrap();
    write(&mut sb, "a.txt", b"again");
    // A directory replaced by a file: two changes at one place.
    sb.remove(&v("empty")).unwrap();
    write(&mut sb, "empty", b"now a file");
    // Renamed away, and the old name taken by something new.
    sb.rename(&v("keep.txt"), &v("kept.txt")).unwrap();
    write(&mut sb, "keep.txt", b"fresh");
    assert_eq!(sorted(changes(&sb)), ["created -→empty", "created -→keep.txt", "deleted empty→-", "modified -→a.txt", "renamed keep.txt→kept.txt"]);
    let fx = fixture("sbd-swap");
    let mut sb = create(&fx);
    sb.rename_batch(&[(v("a.txt"), v("keep.txt")), (v("keep.txt"), v("a.txt"))]).unwrap();
    assert_eq!(sorted(changes(&sb)), ["renamed a.txt→keep.txt", "renamed keep.txt→a.txt"]);
}

#[test]
fn a_removed_directory_is_one_change_even_with_a_child_moved_out() {
    let fx = fixture("sbd-rmdir");
    let mut sb = create(&fx);
    overwrite(&mut sb, "docs/deep/x.bin", b"changed first");
    sb.rename(&v("docs/readme.md"), &v("readme.md")).unwrap();
    sb.remove(&v("docs")).unwrap();
    assert_eq!(sorted(changes(&sb)), ["deleted docs→-", "renamed docs/readme.md→readme.md"]);
}

#[test]
fn pages_totals_and_readers() {
    let fx = fixture("sbd-pages");
    let mut sb = create(&fx);
    for i in 0..25 {
        write(&mut sb, &format!("f{i:02}"), b"x");
    }
    let g = sb.generation();
    let first = sb.diff(Filter::Changes, 0, 10).unwrap();
    assert_eq!((first.total, first.items.len(), first.next, first.generation), (25, 10, Some(10), g));
    assert_eq!(first.counts.created, 25, "totals from the engine, not from the page");
    let last = sb.diff(Filter::Changes, 20, 10).unwrap();
    assert_eq!((last.items.len(), last.next), (5, None));
    assert_eq!(text(&last.items[0].to), "f20", "ordered by path");
    let id = sb.id();
    sb.close().unwrap();
    let reader = fx.store.open_sandbox(id, Mode::Read).unwrap();
    assert_eq!(reader.diff(Filter::Changes, 0, 100).unwrap().total, 25, "a reader sees the same diff");
    let (total, records) = reader.journal(20, 100).unwrap();
    assert_eq!((total, records.len()), (25, 5));
    assert_eq!(records[0]["op"], "write");
    assert_eq!(records[0]["g"], 21);
    assert_eq!(records[0]["p"], "f20");
}
