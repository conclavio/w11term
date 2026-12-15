use super::*;
use crate::app::log_navigation::Travel::{Back, Forward};

fn restore(reader: &mut Reader, travel: Travel) {
    let (ticket, read) = reader.begin_restore(travel).unwrap();
    let result = run(reader, read);
    reader.loaded(ticket, result);
    assert!(reader.ready());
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
