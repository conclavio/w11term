use super::*;

mod history;
mod live_feed;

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

fn jump(reader: &mut Reader, input: &str) {
    reader.set_destination(input.into());
    let target = reader.destination().unwrap();
    let ticket = reader.begin(Some(Travel::Visit));
    let result = run(reader, target);
    reader.loaded(ticket, result);
}

#[test]
fn jump_uses_the_earliest_qualifying_timestamp_and_commits_only_after_success() {
    use std::io::Write as _;
    let mut text = String::from("2026-07-01T00:00:09Z later\n");
    text.push_str(&"untimed\n".repeat(255));
    text.push_str("[2026-06-30T17:00:03.123-0700] first\n2026-07-01T00:00:03.123Z duplicate\n2026-07-01T00:00:12Z last");
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    for snapshot in [
        Snapshot::from_recent(RecentLogSnapshot {
            text,
            dropped: 50,
            shortened: true,
        }),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ] {
        let dropped = snapshot.first;
        let mut reader = open(&Document::new(snapshot));
        reader.query.text = "duplicate".into();
        let search = Read::Search(reader.query.clone());
        complete(&mut reader, search);
        let rows = reader.page.rows.clone();
        let before = reader.position;
        let late = "2026-07-01T00:00:13Z";
        jump(&mut reader, late);
        assert!(reader.ready());
        assert!(
            reader
                .notice
                .as_ref()
                .unwrap()
                .contains("Latest captured timestamp")
        );
        assert_eq!(reader.jump, late);
        assert_eq!(reader.query.text, "duplicate");
        assert_eq!(reader.page.rows, rows);
        assert_eq!(reader.position, before);

        jump(&mut reader, "2026-07-01T05:30:03.122+0530");
        assert!(reader.query.text.is_empty() && reader.jump.is_empty());
        assert!(reader.page.filter.is_none() && reader.notice.is_none());
        assert_eq!(reader.position, 254);
        assert_eq!(reader.focus, Some(256));
        assert_eq!(reader.page.destination, Some(256));
        assert!(reader.page.rows[2].text.ends_with("first"));
        jump(&mut reader, "2026-07-01T00:00:12Z");
        assert_eq!(reader.focus, Some(258));
        assert_eq!(reader.page.rows.len(), 3);
        jump(&mut reader, &(dropped + 1).to_string());
        assert_eq!(reader.focus, Some(0));
        assert_eq!(reader.position, 0);
    }
}

#[test]
fn editing_a_pending_time_jump_cancels_it_and_ignores_its_late_reply() {
    let mut reader = open(&Document::new(Snapshot::new("2026-07-01T00:01:00Z test")));
    reader.set_destination("2026-07-01T00:00:00Z".into());
    let ticket = reader.begin(Some(Travel::Visit));
    let cancel = reader.pending.as_ref().unwrap().cancel.clone();
    let read = run(&reader, reader.destination().unwrap());
    assert!(read.is_ok());
    reader.set_destination("1".into());
    assert!(cancel.is_cancelled());
    reader.loaded(ticket, read);
    assert_eq!(reader.jump, "1");
    assert!(reader.travel.is_none());
    assert_eq!(reader.focus, None);
    assert_eq!(reader.revision, 0);
    assert!(reader.ready());
    reader.set_destination("2026-07-01 not a time".into());
    assert!(reader.destination().is_err());
}

#[test]
fn reader_keys_wrap_at_match_boundaries_and_back_out_one_step_at_a_time() {
    use keys::Action::*;
    let mut reader = open(&document(0));
    assert!(reader.shortcut(Next).is_none());
    assert!(reader.shortcut(Jump).is_none());
    assert!(reader.shortcut(Escape).is_none());
    reader.set_destination("27".into());
    assert!(matches!(reader.shortcut(Jump), Some(Edit::Jump)));
    reader.query.text = "hit".into();
    let search = Read::Search(reader.query.clone());
    complete(&mut reader, search);
    assert!(matches!(reader.shortcut(Next), Some(Edit::ToggleContext)));
    let open = reader.toggle_context().unwrap();
    complete(&mut reader, open);
    assert!(matches!(reader.shortcut(Previous), Some(Edit::Page(49))));
    let last = reader.navigate(49).unwrap();
    complete(&mut reader, last);
    assert!(matches!(reader.shortcut(Next), Some(Edit::Page(0))));
    assert!(matches!(reader.shortcut(Previous), Some(Edit::Page(48))));
    assert!(matches!(reader.shortcut(Escape), Some(Edit::ToggleContext)));
    let back = reader.toggle_context().unwrap();
    complete(&mut reader, back);
    assert!(matches!(reader.shortcut(Escape), Some(Edit::Filter(v)) if v.is_empty()));
    reader.begin(Some(Travel::Visit));
    assert!(reader.shortcut(Jump).is_none());
    assert!(reader.shortcut(Next).is_none());
    assert!(matches!(reader.shortcut(Escape), Some(Edit::Destination(v)) if v.is_empty()));
}

#[test]
fn context_keeps_the_original_result_page_and_the_unfiltered_position() {
    let mut reader = open(&document(400));
    assert!(reader.toggle_context().is_none());
    let before = reader.page.rows.clone();
    let search = Read::Search(Query {
        text: "hit".into(),
        ..Default::default()
    });
    complete(&mut reader, search);
    let results = reader.navigate(reader.total() - PAGE).unwrap();
    complete(&mut reader, results);
    let saved = reader.page.rows.clone();
    let hits = reader.page.filter.clone().unwrap();
    let open = reader.toggle_context().unwrap();
    complete(&mut reader, open);
    assert_eq!(reader.page.first, 18);
    assert_eq!(reader.page.context.as_ref().unwrap().line, 36);
    assert_eq!(reader.page.rows[0].line, 34);
    assert_eq!(reader.page.rows[1].text, "skip 35");
    assert_eq!(reader.page.rows[2].text, "hit 36");
    assert_eq!(reader.page.rows[2].highlight, Some(0..3));
    assert!(reader.page.rows[0].highlight.is_none());
    assert_eq!(reader.position, 68);
    assert_eq!(reader.total(), 50);
    assert!(reader.navigate(50).is_none());
    for rank in [19, 49, 0, 1] {
        let next = reader.navigate(rank).unwrap();
        complete(&mut reader, next);
        assert!(Arc::ptr_eq(&hits, reader.page.filter.as_ref().unwrap()));
        assert_eq!(reader.page.context.as_ref().unwrap().line, 2 * rank);
        assert_eq!(reader.page.rows[0].line, (2 * rank).saturating_sub(2));
    }
    let back = reader.toggle_context().unwrap();
    complete(&mut reader, back);
    assert_eq!(reader.page.first, 18);
    assert!(reader.page.context.is_none());
    assert_eq!(reader.page.rows, saved);
    assert_eq!(reader.position, 68);
    let first = reader.position;
    complete(&mut reader, Read::Lines(first));
    assert_eq!(reader.page.rows, before);
}

#[test]
fn context_centers_late_matches_in_memory_and_on_disk_and_ignores_stale_navigation() {
    use std::io::Write as _;
    let text = format!(
        "before\n{}needle 雪\nafter",
        "界".repeat(log_text::DISPLAY_COLUMNS + 80)
    );
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    for snapshot in [
        Snapshot::new(&text),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ] {
        let mut reader = open(&Document::new(snapshot));
        let search = |query: &str| {
            Read::Search(Query {
                text: query.into(),
                ..Default::default()
            })
        };
        complete(&mut reader, search("needle 雪"));
        let read = reader.toggle_context().unwrap();
        complete(&mut reader, read);
        assert_eq!(reader.page.rows.len(), 3);
        assert!(reader.page.rows[1].text.starts_with('…'));
        assert!(reader.page.rows[1].text.ends_with("needle 雪"));
        let row = &reader.page.rows[1];
        assert_eq!(&row.text[row.highlight.clone().unwrap()], "needle 雪");
        assert_eq!(reader.page.context.as_ref().unwrap().line, 1);
        let back = reader.toggle_context().unwrap();
        let ticket = reader.prepare();
        let late = run(&reader, back);
        assert!(reader.toggle_context().is_none());
        complete(&mut reader, search("absent"));
        reader.loaded(ticket, late);
        assert!(reader.page.rows.is_empty());
        assert!(reader.page.context.is_none());
        assert!(reader.toggle_context().is_none());
    }
}

#[test]
fn opens_the_exact_tail_without_inventing_a_selection() {
    let mut doc = document(0);
    let reader = open(&doc);
    assert_eq!(reader.page.first, 68);
    assert_eq!(reader.position, 68);
    assert_eq!(reader.page.rows.len(), 32);
    assert_eq!(reader.page.rows[0], Row::new(68, "hit 68".into(), None));
    assert_eq!(reader.page.rows[31], Row::new(99, "skip 99".into(), None));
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
        reader.source.snapshot.first + reader.page.rows[0].line + 1,
        469
    );
    for (input, index) in [("401", 0usize), (" 488 ", 87), ("500", 99)] {
        reader.jump = input.into();
        assert_eq!(reader.jump_line(), Ok(index));
        let first = index.saturating_sub(log_text::LINE_CONTEXT);
        complete(&mut reader, Read::Lines(first));
        assert_eq!(reader.page.rows[index - first].line, index);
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
fn gap_jumps_reuse_search_ranks_for_memory_and_indexed_logs_and_reject_stale_menus() {
    use std::io::Write as _;
    let text = format!(
        "{}2026-07-01T00:00:02Z hit\nskip\n2026-07-01T00:00:09Z hit\nhit\n2026-07-01T00:00:15Z hit",
        "2026-07-01T00:00:02Z hit\n".repeat(PAGE + 1)
    );
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    for snapshot in [
        Snapshot::from_recent(RecentLogSnapshot {
            text,
            dropped: 12,
            shortened: true,
        }),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ] {
        let mut reader = open(&Document::new(snapshot));
        reader.query.text = "hit".into();
        let search = Read::Search(reader.query.clone());
        complete(&mut reader, search);
        let revision = reader.revision;
        let filter = reader.page.filter.as_ref().unwrap();
        let mut intervals = filter.gaps().intervals();
        let (duration, start, end) = intervals.next().unwrap();
        assert_eq!(duration, "7 s");
        assert_eq!((start.line, end.line), (PAGE + 1, PAGE + 3));
        assert!(intervals.next().is_none());
        drop(intervals);
        assert!(reader.gap_destination(0, revision).is_none());
        assert!(reader.gap_destination(start.index, revision).is_some());
        let read = reader.gap_destination(end.index, revision).unwrap();
        complete(&mut reader, read);
        let context = reader.page.context.unwrap();
        assert_eq!(context.line, end.line);
        assert_eq!(context.return_to, PAGE);
        assert_eq!(reader.page.first, PAGE + 2);
        assert!(reader.gap_destination(start.index, revision).is_none());
        assert!(
            reader
                .gap_destination(start.index, reader.revision)
                .is_some()
        );
        reader.query.text = "different".into();
        assert!(
            reader
                .gap_destination(start.index, reader.revision)
                .is_none()
        );
    }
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
            whole_word: false,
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
    assert_eq!(reader.page.rows[0].line, 0);
    assert_eq!(reader.position, 36);
    let hits = reader.page.filter.clone().unwrap();
    complete(&mut reader, Read::Matches(hits, PAGE));
    assert_eq!(reader.page.first, PAGE);
    assert_eq!(reader.page.rows.len(), 50 - PAGE);
    assert_eq!(reader.page.rows[0].line, 2 * PAGE);
    assert_eq!(reader.page.rows.last().unwrap().line, 98);
    assert_eq!(reader.position, 36);
    let restore = Read::Lines(reader.position);
    complete(&mut reader, restore);
    assert_eq!(reader.total(), 100);
    assert_eq!(reader.page.first, 36);
    assert_eq!(reader.page.rows, before);
    assert!(reader.page.filter.is_none());
}
