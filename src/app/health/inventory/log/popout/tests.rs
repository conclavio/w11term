use super::*;

fn document(dropped: usize) -> Document {
    let text = (0..100)
        .map(|line| {
            let kind = if line % 2 == 0 { "hit" } else { "skip" };
            format!("{kind} {line}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    Document::new(Snapshot::from_recent(RecentLogSnapshot {
        text,
        dropped,
        shortened: dropped != 0,
    }))
}

fn open(doc: &Document) -> Reader {
    Reader::new(doc.popout_source("Kernel journal".into()).unwrap())
}

fn run(reader: &Reader, read: Read) -> Result<Page, String> {
    read.run(
        &reader.source.snapshot.lines,
        reader.source.timestamps,
        &reader.pending.as_ref().unwrap().cancel,
    )
    .map_err(|error| format!("{error:#}"))
}

fn complete(reader: &mut Reader, read: Read) {
    let ticket = reader.prepare();
    let result = run(reader, read);
    reader.loaded(ticket, result);
}

#[test]
fn opens_the_exact_tail_without_inventing_a_selection() {
    let mut doc = document(0);
    let reader = open(&doc);
    assert_eq!(reader.page.first, 68);
    assert_eq!(reader.position, 68);
    assert_eq!(reader.page.rows.len(), 32);
    assert_eq!(reader.page.rows[0], (68, "hit 68".into()));
    assert_eq!(reader.page.rows[31], (99, "skip 99".into()));
    assert_eq!(reader.focus, None);

    // An earlier bookmark can remain selected after paging away in the drawer.
    doc.opened_entry = Some(67);
    assert_eq!(open(&doc).focus, None);
    doc.selected_line = Some(99);
    assert_eq!(open(&doc).focus, Some(99));
    doc.replace(Snapshot::new("new stream"));
    assert_eq!(reader.total(), 100);
}

#[test]
fn jump_resolves_the_original_line_after_an_omitted_prefix() {
    let mut reader = open(&document(400));
    assert_eq!(
        reader.source.snapshot.first + reader.page.rows[0].0 + 1,
        469
    );
    for (input, index) in [("401", 0usize), (" 488 ", 87), ("500", 99)] {
        reader.jump = input.into();
        assert_eq!(reader.jump_line(), Ok(index));
        let first = index.saturating_sub(log_text::LINE_CONTEXT);
        complete(&mut reader, Read::Lines(first));
        assert_eq!(reader.page.rows[index - first].0, index);
        assert_eq!(reader.position, first);
    }
    for invalid in ["", "0", "400", "501", "-1", "4o1"] {
        reader.jump = invalid.into();
        assert!(reader.jump_line().is_err(), "{invalid}");
    }
}

#[test]
fn a_superseded_read_cannot_commit_a_page_or_discard_its_successor() {
    let mut reader = open(&document(0));
    let stale = reader.prepare();
    let cancel = reader.pending.as_ref().unwrap().cancel.clone();
    let old_page = run(&reader, Read::Lines(0)).unwrap();
    let current = reader.prepare();
    assert!(cancel.is_cancelled());
    reader.loaded(stale.clone(), Ok(old_page));
    reader.loaded(stale, Err("late failure".into()));
    assert!(reader.current(&current));
    assert!(!reader.ready());
    assert!(reader.error.is_none());
    assert_eq!(reader.revision, 0);
    assert_eq!(reader.position, 68);
    let page = run(&reader, Read::Lines(36));
    reader.loaded(current.clone(), page);
    reader.loaded(current, Err("duplicate".into()));
    assert!(reader.ready());
    assert_eq!(reader.revision, 1);
    assert_eq!(reader.page.first, 36);
    assert_eq!(reader.position, 36);

    reader.prepare();
    let pending = reader.pending.as_ref().unwrap().cancel.clone();
    drop(reader);
    assert!(pending.is_cancelled());
}

#[test]
fn invalid_filter_then_matching_pages_keep_the_unfiltered_position() {
    let mut reader = open(&document(0));
    complete(&mut reader, Read::Lines(36));
    let before = reader.page.rows.clone();
    let search = |text: &str| {
        Read::Search(Query {
            text: text.into(),
            regex: true,
            match_case: true,
        })
    };
    complete(&mut reader, search("["));
    assert!(!reader.ready());
    assert!(reader.error.is_some());
    assert_eq!(reader.page.rows, before);
    complete(&mut reader, search("^hit "));
    assert!(reader.ready());
    assert_eq!(reader.total(), 50);
    assert_eq!(reader.page.first, 0);
    assert_eq!(reader.page.rows[0].0, 0);
    assert_eq!(reader.position, 36);
    let hits = reader.page.filter.clone().unwrap();
    complete(&mut reader, Read::Matches(hits, PAGE));
    assert_eq!(reader.page.first, PAGE);
    assert_eq!(reader.page.rows.len(), 50 - PAGE);
    assert_eq!(reader.page.rows[0].0, 2 * PAGE);
    assert_eq!(reader.page.rows.last().unwrap().0, 98);
    assert_eq!(reader.position, 36);
    let restore = Read::Lines(reader.position);
    complete(&mut reader, restore);
    assert_eq!(reader.total(), 100);
    assert_eq!(reader.page.first, 36);
    assert_eq!(reader.page.rows, before);
    assert!(reader.page.filter.is_none());
}
