use super::*;
use crate::app::log_navigation::Travel::{Back, Forward};

fn restore(reader: &mut Reader, travel: Travel) {
    let (ticket, read) = reader.begin_restore(travel).unwrap();
    let result = run(reader, read);
    reader.loaded(ticket, result);
    assert!(reader.ready());
}

#[test]
fn a_saved_search_visit_can_be_canceled_and_revisited_with_all_options() {
    let mut reader = open(&document(0));
    let original = reader.location();
    let query = Query {
        text: "^hit (2|4)".into(),
        regex: true,
        match_case: true,
        whole_word: true,
    };
    let ticket = reader.begin(Some(Travel::Visit));
    let late = run(&reader, Read::Search(query.clone()));
    assert!(reader.shortcut(keys::Action::Escape).is_none());
    reader.loaded(ticket, late);
    assert!(reader.ready() && reader.location() == original);
    assert!(!reader.history.can_back());
    let ticket = reader.begin(Some(Travel::Visit));
    let page = run(&reader, Read::Search(query.clone()));
    reader.loaded(ticket, page);
    assert_eq!(reader.total(), 2);
    assert!(reader.query == query);
    restore(&mut reader, Back);
    assert!(reader.location() == original);
    restore(&mut reader, Forward);
    assert_eq!(reader.total(), 2);
    assert!(reader.query == query);
}

#[test]
fn matching_line_jumps_cross_index_anchors_and_reuse_the_search_during_travel() {
    use std::io::Write as _;
    let count = disk::MATCH_STRIDE + 3;
    let text = "skip\n界 hit hit\n".repeat(count);
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    for snapshot in [
        Snapshot::new(&text),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ] {
        let mut reader = open(&Document::new(snapshot));
        let position = reader.position;
        let query = Query {
            text: "^界 hit".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        reader.query = query.clone();
        complete(&mut reader, Read::Search(query.clone()));
        let filter = reader.page.filter.clone().unwrap();
        let original = reader.page.rows.clone();
        jump(&mut reader, &format!(" #{count} "));
        assert_eq!(reader.page.first, count - 1);
        assert_eq!(reader.page.context.unwrap().line, count * 2 - 1);
        assert_eq!(reader.position, position);
        assert!(reader.query == query);
        assert!(reader.jump.is_empty());
        assert_eq!(
            reader.page.rows.last().unwrap().highlight,
            Some(0.."界 hit".len())
        );
        restore(&mut reader, Back);
        assert!(Arc::ptr_eq(reader.page.filter.as_ref().unwrap(), &filter));
        assert_eq!(reader.page.rows, original);
        restore(&mut reader, Forward);
        assert!(Arc::ptr_eq(reader.page.filter.as_ref().unwrap(), &filter));
        assert_eq!(reader.page.first, count - 1);
        let back = reader.toggle_context().unwrap();
        complete(&mut reader, back);
        assert_eq!(reader.page.first, disk::MATCH_STRIDE);
        assert_eq!(reader.page.rows.len(), 3);
    }
}

#[test]
fn match_numbers_are_independent_of_log_numbers_and_keep_an_unaligned_page() {
    let mut reader = open(&document(400));
    reader.set_destination("#1".into());
    assert!(reader.destination().is_err());
    reader.query.text = "hit".into();
    let search = Read::Search(reader.query.clone());
    complete(&mut reader, search);
    let tail = reader.navigate(50 - PAGE).unwrap();
    complete(&mut reader, tail);
    let rows = reader.page.rows.clone();
    jump(&mut reader, "#24");
    assert_eq!(reader.page.context.unwrap().line, 46);
    assert_eq!(reader.page.first, 23);
    let back = reader.toggle_context().unwrap();
    complete(&mut reader, back);
    assert_eq!(reader.page.rows, rows);
    jump(&mut reader, "424");
    assert_eq!(reader.focus, Some(23));
    assert!(reader.query.text.is_empty());
    assert!(reader.page.filter.is_none());
}

#[test]
fn invalid_or_stale_match_numbers_leave_the_results_and_history_untouched() {
    let mut reader = open(&document(0));
    reader.query.text = "hit".into();
    let search = Read::Search(reader.query.clone());
    complete(&mut reader, search);
    let rows = reader.page.rows.clone();
    for invalid in [
        "#",
        "#0",
        "#-1",
        "#+2",
        "#1:2",
        "#51",
        "#18446744073709551616",
    ] {
        reader.set_destination(invalid.into());
        assert!(!reader.time_input());
        assert_eq!(
            reader.destination().err().as_deref(),
            Some("Enter a match from #1 to #50.")
        );
    }
    reader.set_destination("#5".into());
    let read = reader.destination().unwrap();
    let ticket = reader.begin(Some(Travel::Visit));
    let stale = run(&reader, read);
    reader.set_destination("#6".into());
    reader.loaded(ticket, stale);
    assert_eq!(reader.page.rows, rows);
    assert!(!reader.history.can_back());
    reader.query.text = "missing".into();
    assert!(reader.destination().is_err());
    let search = Read::Search(reader.query.clone());
    complete(&mut reader, search);
    assert_eq!(
        reader.destination().err().as_deref(),
        Some("No matching lines. Try another filter.")
    );
    assert!(!reader.history.can_back());
}

#[test]
fn detached_search_keeps_the_selected_match_and_original_page_in_memory_and_on_disk() {
    use std::io::Write as _;
    let text = "skip\nWorker 17\nworker 18\n".repeat(PAGE + 5);
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    for snapshot in [
        Snapshot::new(&text),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ] {
        let mut doc = Document::new(snapshot);
        let query = Query {
            text: "^Worker [0-9]+$".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        doc.query = query.clone();
        let cancel = TransferCancel::default();
        let mut matches = Matches::new(
            doc.snapshot
                .lines
                .find(&query, doc.timestamps, &cancel)
                .unwrap(),
        );
        matches.selected = matches.hits.last();
        let selected = matches.selected.unwrap();
        doc.matches = Some(matches);
        doc.first = selected.line - MATCH_CONTEXT;
        doc.disk_page = doc
            .snapshot
            .index()
            .map(|index| index.page(doc.first, &cancel).unwrap());

        let mut reader = open(&doc);
        assert!(reader.query == query);
        assert_eq!(reader.page.first, PAGE + 4);
        assert_eq!(reader.page.rows[0].line, doc.first);
        assert_eq!(reader.page.context.unwrap().line, selected.line);
        assert_eq!(reader.page.rows[MATCH_CONTEXT].highlight, Some(0..9));
        assert_eq!(
            reader
                .page
                .rows
                .iter()
                .filter(|row| row.highlight.is_some())
                .count(),
            1
        );
        let original = reader.page.rows.clone();
        // Replacing the source cannot disturb the detached match index.
        doc.replace(Snapshot::new("unrelated"));
        jump(&mut reader, "1");
        restore(&mut reader, Back);
        assert_eq!(reader.page.rows, original);
        assert!(reader.query == query);
        let next = reader.navigate(0).unwrap();
        complete(&mut reader, next);
        assert_eq!(reader.page.context.unwrap().line, 1);
        let back = reader.toggle_context().unwrap();
        complete(&mut reader, back);
        assert_eq!(reader.page.first, PAGE);
        assert_eq!(reader.page.rows.len(), 5);
        assert_eq!(reader.page.rows.last().unwrap().line, selected.line);
    }
}

#[test]
fn offscreen_search_and_explicit_line_selections_do_not_override_the_visible_page() {
    let mut doc = document(400);
    doc.query.text = "hit".into();
    doc.matches = Some(Matches::new(
        doc.snapshot
            .lines
            .find(&doc.query, doc.timestamps, &Default::default())
            .unwrap(),
    ));
    assert_eq!(doc.selected().unwrap().line, 0);
    assert!(open(&doc).page.filter.is_none());
    doc.first = 0;
    doc.selected_line = Some(1);
    let reader = open(&doc);
    assert_eq!(reader.focus, Some(1));
    assert!(reader.query.text.is_empty());
    assert!(reader.page.context.is_none());
    assert!(reader.page.filter.is_none());
    doc.selected_line = None;
    let reader = open(&doc);
    assert_eq!(reader.page.context.unwrap().line, 0);
    assert_eq!(reader.source.snapshot.first, 400);
}

#[test]
fn back_rebuilds_the_filter_and_returns_to_the_exact_context_and_tail() {
    let mut doc = document(400);
    doc.selected_line = Some(92);
    let mut reader = open(&doc);
    let original = reader.page.rows.clone();
    let query = Query {
        text: "^hit [0-9]+$".into(),
        regex: true,
        match_case: true,
        whole_word: false,
    };
    reader.query = query.clone();
    complete(&mut reader, Read::Search(query.clone()));
    let tail = reader.navigate(reader.total() - PAGE).unwrap();
    complete(&mut reader, tail);
    let results = reader.page.rows.clone();
    let context = reader.toggle_context().unwrap();
    complete(&mut reader, context);
    let step = reader.navigate(49).unwrap();
    complete(&mut reader, step);
    let neighbors = reader.page.rows.clone();
    let old_index = Arc::downgrade(reader.page.filter.as_ref().unwrap());

    jump(&mut reader, "407");
    assert!(old_index.upgrade().is_none());
    assert_eq!(reader.focus, Some(6));
    assert_eq!(reader.position, 4);
    // Changing options while the filter is empty should not change its history.
    reader.query.regex = false;
    reader.query.match_case = false;
    restore(&mut reader, Back);
    assert!(reader.query == query);
    assert_eq!(reader.page.first, 49);
    assert_eq!(reader.page.context.as_ref().unwrap().line, 98);
    assert_eq!(reader.page.rows, neighbors);
    assert_eq!(reader.position, 68);
    assert_eq!(reader.focus, Some(92));

    let results_view = reader.toggle_context().unwrap();
    complete(&mut reader, results_view);
    assert_eq!(reader.page.first, 18);
    assert_eq!(reader.page.rows, results);
    reader.query.text.clear();
    let clear = Read::Lines(reader.position);
    complete(&mut reader, clear);
    assert_eq!(reader.page.rows, original);
    assert_eq!(reader.focus, Some(92));
}

#[test]
fn failed_travel_keeps_both_directions_retryable_and_a_new_jump_branches() {
    let mut reader = open(&document(0));
    jump(&mut reader, "14");
    jump(&mut reader, "58");
    for (direction, before, after) in [(Back, 57, 13), (Forward, 13, 57)] {
        let revision = reader.revision;
        let rows = reader.page.rows.clone();
        let (ticket, _) = reader.begin_restore(direction).unwrap();
        reader.loaded(ticket, Err("read failed".into()));
        assert_eq!(reader.revision, revision);
        assert_eq!(reader.page.rows, rows);
        assert_eq!(reader.focus, Some(before));
        restore(&mut reader, direction);
        assert_eq!(reader.focus, Some(after));
        assert_eq!(reader.page.destination, Some(after));
        assert_eq!(reader.position, after - log_text::LINE_CONTEXT);
    }
    restore(&mut reader, Back);
    assert!(reader.history.can_forward());
    jump(&mut reader, "2026-07-01T00:00:00Z"); // No timestamps in this snapshot.
    assert!(reader.history.can_forward());
    jump(&mut reader, "99");
    assert!(!reader.history.can_forward());
    restore(&mut reader, Back);
    assert_eq!(reader.focus, Some(13));
}

#[test]
fn invalid_search_draft_cannot_block_history() {
    let mut reader = open(&document(0));
    reader.query.text = "hit".into();
    let query = reader.query.clone();
    complete(&mut reader, Read::Search(query.clone()));
    let displayed = reader.page.rows.clone();
    reader.query.regex = true;
    reader.query.text = "[".into();
    let invalid = Read::Search(reader.query.clone());
    complete(&mut reader, invalid);
    assert!(reader.error.is_some());
    jump(&mut reader, "38");
    assert_eq!(reader.focus, Some(37));
    restore(&mut reader, Back);
    assert!(reader.query == query);
    assert_eq!(reader.page.rows, displayed);
}

#[test]
fn superseded_restore_never_consumes_history_or_replaces_the_new_request() {
    let mut reader = open(&document(0));
    jump(&mut reader, "7");
    let (ticket, read) = reader.begin_restore(Back).unwrap();
    let cancel = reader.pending.as_ref().unwrap().cancel.clone();
    let stale = run(&reader, read).unwrap();
    reader.query.text = "skip".into();
    let current = reader.prepare();
    assert!(cancel.is_cancelled());
    reader.loaded(ticket, Ok(stale));
    assert!(reader.current(&current));
    let new_page = run(&reader, Read::Search(reader.query.clone()));
    reader.loaded(current, new_page);
    assert_eq!(reader.total(), 50);
    assert_eq!(reader.query.text, "skip");
    assert!(reader.history.can_back());
    assert!(!reader.history.can_forward());
    restore(&mut reader, Back);
    assert_eq!(reader.position, 68);
    assert_eq!(reader.focus, None);
    assert!(reader.query.text.is_empty());
    assert!(!reader.history.can_back());
}
