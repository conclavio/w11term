use super::*;
use crate::{
    options::Source,
    session::{BookmarkRangeOutput, RangeScroll, Session},
    terminal::create_with_profile,
};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use wezterm_term::TerminalSize;

fn size() -> TerminalSize {
    TerminalSize {
        cols: 16,
        rows: 3,
        ..Default::default()
    }
}

fn terminal(limit: u32) -> Terminal {
    let (writer, _) = mpsc::unbounded_channel();
    create_with_profile(
        size(),
        writer,
        limit.try_into().unwrap(),
        Default::default(),
    )
}

fn frame(term: &Terminal, offset: usize) -> Snapshot {
    Snapshot::capture(term, None, 1, offset, String::new(), 0)
}

const LINES: &str = "A\r\nB\r\nC\r\nD\r\nE\r\nF";

#[test]
fn scrollback_bookmark_tracks_reflow_and_forgets_evicted_or_erased_rows() {
    let mut term = terminal(8);
    term.advance_bytes("abcdefghijklMNOP\r\nB\r\nC\r\nD\r\nE");
    let old = frame(&term, 2);
    old.bookmark_target().unwrap().toggle(&mut term, 0);
    assert_eq!(&*frame(&term, 0).scrollback_bookmarks, &[0]);
    let stale = old.bookmark_target().unwrap();
    term.resize(TerminalSize { cols: 8, ..size() });
    stale.toggle(&mut term, 0);
    let live = frame(&term, 0);
    assert_eq!(&*live.scrollback_bookmarks, &[0]);
    let target = live.adjacent_bookmark(true).unwrap();
    let marked = frame(&term, target.offset(&term, 0).unwrap());
    assert_eq!(marked.rows[0].as_str().trim_end(), "abcdefgh");
    marked.bookmark_target().unwrap().toggle(&mut term, 0);
    assert!(frame(&term, 0).scrollback_bookmarks.is_empty());
    marked.bookmark_target().unwrap().toggle(&mut term, 0);
    term.advance_bytes("\r\nZ".repeat(16));
    assert!(frame(&term, 0).scrollback_bookmarks.is_empty());
    assert_eq!(target.offset(&term, 0), None);
    frame(&term, 2)
        .bookmark_target()
        .unwrap()
        .toggle(&mut term, 0);
    assert_eq!(frame(&term, 0).scrollback_bookmarks.len(), 1);
    term.advance_bytes("\x1b[3J");
    assert!(frame(&term, 0).scrollback_bookmarks.is_empty());
}

#[test]
fn scrollback_bookmark_uses_the_live_caret_column_and_refuses_stale_screen_requests() {
    let mut term = terminal(8);
    term.advance_bytes("abcdefghijklMN");
    let req = frame(&term, 0).bookmark_target().unwrap();
    req.toggle(&mut term, 1);
    assert!(frame(&term, 0).scrollback_bookmarks.is_empty());
    req.toggle(&mut term, 0);
    term.advance_bytes("\r\nB\r\nC\r\nD\r\nE");
    term.resize(TerminalSize { cols: 8, ..size() });
    let frame_before = frame(&term, 0);
    assert_eq!(&*frame_before.scrollback_bookmarks, &[1]);
    let jump = frame_before.adjacent_bookmark(true).unwrap();
    let marked = frame(&term, jump.offset(&term, 0).unwrap());
    assert_eq!(marked.rows[0].as_str().trim_end(), "ijklMN");
    term.advance_bytes("\x1b[?1049h");
    assert!(frame(&term, 0).bookmark_target().is_none());
    assert!(frame(&term, 0).scrollback_bookmarks.is_empty());
    term.advance_bytes("\x1b[?1049l");
    assert_eq!(&*frame(&term, 0).scrollback_bookmarks, &[1]);
}

#[test]
fn copy_bookmark_follows_the_selected_cell_and_rejects_stale_removals() {
    use crate::interaction::Point;
    let mut term = terminal(8);
    term.advance_bytes("top\r\nabcdefghijKL\r\nbottom");
    let cursor = Point { row: 1, col: 10 };
    let add = frame(&term, 0).copy_bookmark_target(cursor).unwrap();
    assert!(!add.toggle(&mut term, 1));
    assert!(add.toggle(&mut term, 0));
    assert!(!add.toggle(&mut term, 0));
    let marked = frame(&term, 0);
    assert_eq!(&*marked.scrollback_bookmarks, &[1]);
    let remove = marked.copy_bookmark_target(cursor).unwrap();
    assert!(remove.toggle(&mut term, 0));
    assert!(add.toggle(&mut term, 0));
    assert!(!remove.toggle(&mut term, 0));
    let current = frame(&term, 0).copy_bookmark_target(cursor).unwrap();
    term.resize(TerminalSize { cols: 8, ..size() });
    assert!(!current.toggle(&mut term, 0));
    assert_eq!(&*frame(&term, 0).scrollback_bookmarks, &[2]);
}

#[test]
fn copy_bookmark_checks_the_displayed_line_before_toggling() {
    let mut term = terminal(8);
    term.advance_bytes("alpha\r\nbravo\r\ncharlie");
    let cursor = crate::interaction::Point { row: 1, col: 2 };
    let add = frame(&term, 0).copy_bookmark_target(cursor).unwrap();
    term.advance_bytes("\x1b[2;1Hother");
    assert!(!add.toggle(&mut term, 0));
    let fresh = frame(&term, 0).copy_bookmark_target(cursor).unwrap();
    term.advance_bytes("\x1b[3;1Hmore");
    assert!(fresh.toggle(&mut term, 0));
    term.advance_bytes("\x1b[?1049h");
    assert!(frame(&term, 0).copy_bookmark_target(cursor).is_none());
}

#[test]
fn bookmark_search_reads_retained_rows_and_masks_concealed_cells() {
    let mut term = terminal(8);
    term.advance_bytes("A\x1b[8msecret\x1b[28m Ω\r\nB\r\nC\r\nD\r\nE");
    assert!(
        frame(&term, 2)
            .bookmark_target()
            .unwrap()
            .toggle(&mut term, 0)
    );
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let rows = scope.list(&term, 0).unwrap();
    assert_eq!(rows.len(), 1);
    let key = rows[0].key;
    assert_eq!((key.row, rows[0].excerpt.as_str()), (0, "A Ω"));
    assert_eq!(scope.offset(&term, 0, key), Some(2));
    assert_eq!(scope.offset(&term, 0, BookmarkKey { row: 1, ..key }), None);
    assert!(scope.list(&term, 1).is_none());
    term.advance_bytes("\x1b[?2026h");
    assert!(scope.list(&term, 0).is_none());
    assert_eq!(scope.offset(&term, 0, key), None);
    term.advance_bytes("\x1b[?2026l");
    let target = frame(&term, 2).bookmark_target().unwrap();
    assert!(target.toggle(&mut term, 0));
    assert_eq!(scope.offset(&term, 0, key), None);
    assert!(target.toggle(&mut term, 0));
    assert_eq!(scope.offset(&term, 0, key), None);
    assert!(
        !term
            .screen_mut()
            .set_scrollback_bookmark_label(key.id, Some("stale".into()))
    );
    assert!(scope.list(&term, 0).unwrap()[0].label.is_none());
    term.resize(TerminalSize { cols: 8, ..size() });
    assert!(scope.list(&term, 0).is_none());
    assert_eq!(scope.offset(&term, 0, key), None);
    let fresh = frame(&term, 0).bookmark_screen().unwrap();
    // The visible suffix wraps to the next physical row at eight columns.
    let entry = fresh.list(&term, 0).unwrap().pop().unwrap();
    assert_eq!(entry.excerpt, "A");
    term.advance_bytes("\x1b[3J");
    assert_eq!(fresh.offset(&term, 0, entry.key), None);
}

#[test]
fn bookmark_line_includes_wrapped_text_but_excludes_other_rows_and_concealed_cells() {
    let mut term = terminal(12);
    term.advance_bytes("  0123456789abcd\x1b[8msecret\x1b[28m Ω end   ");
    assert!(
        frame(&term, 0)
            .bookmark_target()
            .unwrap()
            .toggle(&mut term, 0)
    );
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let mark = scope.list(&term, 0).unwrap().pop().unwrap();
    assert_eq!(mark.key.row, 1);
    let read = |term: &Terminal| scope.line_text(term, 0, mark.key, mark.observed);
    assert_eq!(read(&term).unwrap(), "  0123456789abcd       Ω end");
    term.advance_bytes("\r\nother\r\nnew tail");
    assert_eq!(read(&term).unwrap(), "  0123456789abcd       Ω end");
    assert!(scope.line_text(&term, 1, mark.key, mark.observed).is_err());
    term.resize(TerminalSize { cols: 10, ..size() });
    assert!(read(&term).is_err());
}

#[test]
fn bookmark_range_reads_full_wrapped_lines_in_screen_order_and_ignores_the_tail() {
    let mut term = terminal(20);
    term.advance_bytes("before\r\n0123456789abcdef first\r\n\r\n  a\x1b[8msecret\x1b[28m b   \r\nend of range wraps\r\nafter");
    assert!(term.screen_mut().toggle_scrollback_bookmark(2, 0));
    assert!(term.screen_mut().toggle_scrollback_bookmark(5, 0));
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let marks = scope.list(&term, 0).unwrap();
    let endpoints = [1, 0].map(|i| (marks[i].key, marks[i].observed));
    let expected = "0123456789abcdef first\r\n\r\n  a       b\r\nend of range wraps";
    assert_eq!(
        scope
            .range_text(&term, 0, endpoints, BookmarkRangeOutput::Clipboard)
            .unwrap(),
        expected
    );
    term.advance_bytes("\r\nmore output\r\nappended");
    assert_eq!(
        scope
            .range_text(&term, 0, endpoints, BookmarkRangeOutput::Clipboard)
            .unwrap(),
        expected
    );
    assert!(
        scope
            .range_text(&term, 1, endpoints, BookmarkRangeOutput::Clipboard)
            .is_err()
    );
    term.advance_bytes("\x1b[?1049h");
    assert!(
        scope
            .range_text(&term, 0, endpoints, BookmarkRangeOutput::Clipboard)
            .is_err()
    );
}

#[test]
fn bookmark_range_rejects_interior_changes_and_same_row_replacement_marks() {
    let mut term = terminal(10);
    term.advance_bytes("first\r\nmiddle\r\nlast");
    for row in [0, 2] {
        assert!(term.screen_mut().toggle_scrollback_bookmark(row, 0));
    }
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let read = |term: &Terminal| {
        let marks = scope.list(term, 0).unwrap();
        [0, 1].map(|i| (marks[i].key, marks[i].observed))
    };
    let original = read(&term);
    term.advance_bytes("\x1b[2;1Hinside");
    assert_eq!(
        scope.range_text(&term, 0, original, BookmarkRangeOutput::Clipboard),
        Err("Bookmark range changed. Press F5 to refresh.")
    );
    let fresh = read(&term);
    assert_eq!(
        scope
            .range_text(&term, 0, fresh, BookmarkRangeOutput::Clipboard)
            .unwrap(),
        "first\r\ninside\r\nlast"
    );
    assert!(term.screen_mut().remove_scrollback_bookmark(fresh[1].0.id));
    assert!(term.screen_mut().toggle_scrollback_bookmark(2, 0));
    assert!(!frame(&term, 0).has_bookmark(fresh[1].0));
    assert!(
        scope
            .range_text(&term, 0, fresh, BookmarkRangeOutput::Clipboard)
            .is_err()
    );
}

#[test]
fn bookmark_range_emits_a_shared_logical_line_once_and_rejects_partial_eviction() {
    let mut term = terminal(1);
    term.advance_bytes("0123456789abcdefsuffix");
    for row in [0, 1] {
        assert!(term.screen_mut().toggle_scrollback_bookmark(row, 0));
    }
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let marks = scope.list(&term, 0).unwrap();
    let endpoints = [0, 1].map(|i| (marks[i].key, marks[i].observed));
    assert_eq!(
        scope
            .range_text(&term, 0, endpoints, BookmarkRangeOutput::Clipboard)
            .unwrap(),
        "0123456789abcdefsuffix"
    );
    assert!(
        scope
            .range_text(&term, 0, [endpoints[0]; 2], BookmarkRangeOutput::Clipboard)
            .is_err()
    );
    term.advance_bytes("\r\na\r\nb\r\nc");
    assert!(
        scope
            .range_text(&term, 0, endpoints, BookmarkRangeOutput::Clipboard)
            .is_err()
    );
}

#[test]
fn bookmark_line_rejects_a_partially_evicted_wrapped_line() {
    let mut term = terminal(1);
    term.advance_bytes("0123456789abcdefsuffix");
    assert!(
        frame(&term, 0)
            .bookmark_target()
            .unwrap()
            .toggle(&mut term, 0)
    );
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let mark = scope.list(&term, 0).unwrap().pop().unwrap();
    term.advance_bytes("\r\nA\r\nB\r\nC");
    assert!(scope.offset(&term, 0, mark.key).is_some());
    assert!(scope.line_text(&term, 0, mark.key, mark.observed).is_err());
    let fresh = scope.list(&term, 0).unwrap().pop().unwrap();
    assert_eq!(
        scope
            .line_text(&term, 0, fresh.key, fresh.observed)
            .unwrap(),
        "suffix"
    );
}

#[test]
fn bookmark_line_refuses_rewrites_replacement_marks_and_invisible_only_text() {
    let mut term = terminal(8);
    term.advance_bytes("0123456789abcdefsuffix");
    assert!(
        frame(&term, 0)
            .bookmark_target()
            .unwrap()
            .toggle(&mut term, 0)
    );
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let mark = scope.list(&term, 0).unwrap().pop().unwrap();
    // Only the first physical row changes, not the marked second row.
    term.advance_bytes("\x1b[1;1Hchanged");
    assert!(scope.line_text(&term, 0, mark.key, mark.observed).is_err());
    let fresh = scope.list(&term, 0).unwrap().pop().unwrap();
    assert_eq!(
        scope
            .line_text(&term, 0, fresh.key, fresh.observed)
            .unwrap(),
        "changed789abcdefsuffix"
    );
    term.advance_bytes("\x1b[2;1H");
    let toggle = frame(&term, 0).bookmark_target().unwrap();
    assert!(toggle.toggle(&mut term, 0));
    assert!(toggle.toggle(&mut term, 0));
    assert!(
        scope
            .line_text(&term, 0, fresh.key, fresh.observed)
            .is_err()
    );

    let mut term = terminal(8);
    term.advance_bytes("\x1b[8msecret");
    assert!(
        frame(&term, 0)
            .bookmark_target()
            .unwrap()
            .toggle(&mut term, 0)
    );
    let scope = frame(&term, 0).bookmark_screen().unwrap();
    let mark = scope.list(&term, 0).unwrap().pop().unwrap();
    assert_eq!(
        scope.line_text(&term, 0, mark.key, mark.observed),
        Err("No visible text on this line.")
    );
}

#[test]
fn named_bookmarks_survive_joining_and_splitting_a_wrapped_line() {
    let mut term = terminal(8);
    term.resize(TerminalSize { cols: 8, ..size() });
    term.advance_bytes("abc");
    frame(&term, 0)
        .bookmark_target()
        .unwrap()
        .toggle(&mut term, 0);
    term.advance_bytes("defghijkl");
    frame(&term, 0)
        .bookmark_target()
        .unwrap()
        .toggle(&mut term, 0);
    let entries = |term: &Terminal| {
        frame(term, 0)
            .bookmark_screen()
            .unwrap()
            .list(term, 0)
            .unwrap()
    };
    let original = entries(&term);
    assert_eq!(original.len(), 2);
    for (entry, name) in original.iter().zip(["first", "second"]) {
        assert!(
            term.screen_mut()
                .set_scrollback_bookmark_label(entry.key.id, Some(name.into()))
        );
    }
    for (cols, rows) in [(16, [0, 0]), (8, [0, 1])] {
        term.resize(TerminalSize { cols, ..size() });
        let cursor = crate::interaction::Point { row: 0, col: 0 };
        assert_eq!(
            frame(&term, 0).copy_bookmark_target(cursor).is_some(),
            cols == 8
        );
        let marks = entries(&term);
        assert_eq!(marks.len(), 2);
        for i in 0..2 {
            assert_eq!(marks[i].key.row, rows[i]);
            assert_eq!(marks[i].key.id, original[i].key.id);
            assert_eq!(marks[i].label.as_deref(), Some(["first", "second"][i]));
        }
    }
    term.resize(size());
    assert!(
        term.screen_mut()
            .remove_scrollback_bookmark(original[0].key.id)
    );
    assert!(
        !term
            .screen_mut()
            .remove_scrollback_bookmark(original[0].key.id)
    );
    term.resize(TerminalSize { cols: 8, ..size() });
    let remaining = entries(&term);
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].key, original[1].key);
    assert_eq!(remaining[0].label.as_deref(), Some("second"));
}

#[test]
fn bookmark_excerpt_handles_indentation_and_bounds_long_graphemes() {
    let text = format!("{}Q{}", " ".repeat(350), "\u{301}".repeat(1500));
    let line = wezterm_term::Line::from_text(&text, &Default::default(), 0, None);
    let excerpt = bookmark_excerpt(&line);
    assert!(excerpt.starts_with('Q'));
    assert_eq!(excerpt.chars().count(), 200);
}

#[test]
fn drag_targets_keep_the_same_row_or_clamp_to_the_oldest_survivor() {
    let mut term = terminal(4);
    term.advance_bytes(LINES);
    let view = frame(&term, 2).scrollback_view().unwrap();
    assert_eq!((view.oldest, view.top, view.live, view.rows), (0, 1, 3, 3));
    let captured_live_row = view.target(Some(view.live));
    let evicted = view.target(Some(view.top));
    let Command::JumpViewport(mark) = view.jump_to(Some(view.top)) else {
        unreachable!()
    };
    let follow_output = view.target(None);

    term.advance_bytes("\r\nG\r\nH\r\nI");
    let next = frame(&term, 0).scrollback_view().unwrap();
    assert!(view.same_screen(&next));
    assert_eq!((next.oldest, next.top, next.live), (2, 6, 6));
    assert_eq!(mark.offset(&term, 0), None);
    for (target, expected_top, expected_line) in [
        (captured_live_row, 3, "D"),
        (evicted, 2, "C"),
        (view.target(Some(isize::MIN)), 2, "C"),
        (view.target(Some(isize::MAX)), 6, "G"),
        (follow_output, 6, "G"),
    ] {
        let shown = frame(&term, target.offset(&term, 0).unwrap());
        assert_eq!(shown.first_stable_row, expected_top);
        assert_eq!(shown.rows[0].as_str().trim_end(), expected_line);
    }
}

#[test]
fn scrollback_jump_history_skips_evicted_rows_and_follows_live_output() {
    let mut term = terminal(4);
    term.advance_bytes(LINES);
    let mut history = JumpHistory::default();
    let view = frame(&term, 0).scrollback_view().unwrap();
    // Live -> B -> A -> C. Both intermediate rows age out.
    for (from, to) in [(0, 2), (2, 3), (3, 1)] {
        history.record(
            ScrollbackTarget::position(&term, 0, from).unwrap(),
            &term,
            0,
            to,
        );
    }
    term.advance_bytes("\r\nG\r\nH\r\nI");
    assert_eq!(history.navigate(&term, 0, 4, view, false), Some(0));
    let mut live = frame(&term, 0);
    history.decorate(&mut live);
    assert!(live.history_jump(false).is_none());
    assert!(live.history_jump(true).is_some());
    assert_eq!(live.history_destination(true), Some(4));
    // A no-op jump cannot clear Forward.
    history.record(
        ScrollbackTarget::position(&term, 0, 0).unwrap(),
        &term,
        0,
        0,
    );
    assert_eq!(history.navigate(&term, 0, 0, view, true), Some(4));
    let mut earlier = frame(&term, 4);
    history.decorate(&mut earlier);
    assert_eq!(earlier.history_destination(false), Some(0));
    assert_eq!(earlier.history_destination(true), None);
}

#[test]
fn scrollback_jump_history_refuses_other_screens_and_synchronized_output() {
    let mut term = terminal(8);
    term.advance_bytes(LINES);
    let mut history = JumpHistory::default();
    let view = frame(&term, 0).scrollback_view().unwrap();
    history.record(
        ScrollbackTarget::position(&term, 0, 2).unwrap(),
        &term,
        0,
        0,
    );
    assert_eq!(history.navigate(&term, 1, 0, view, false), None);
    term.advance_bytes("\x1b[?2026h");
    assert_eq!(history.navigate(&term, 0, 0, view, false), None);
    term.advance_bytes("\x1b[?2026l");
    assert_eq!(history.navigate(&term, 0, 0, view, false), Some(2));
    term.advance_bytes("\x1b[?1049h");
    assert_eq!(history.navigate(&term, 0, 0, view, true), None);
    term.advance_bytes("\x1b[?1049l\x1b[3J");
    term.advance_bytes(LINES);
    let current = frame(&term, 2).scrollback_view().unwrap();
    assert_eq!(history.navigate(&term, 0, 2, current, true), None);
    history.record(
        ScrollbackTarget::position(&term, 0, 2).unwrap(),
        &term,
        0,
        0,
    );
    term.resize(TerminalSize { cols: 10, ..size() });
    assert_eq!(history.navigate(&term, 0, 0, current, false), None);
}

#[test]
fn scrollback_jump_history_is_bounded_and_new_jumps_replace_forward() {
    let mut term = terminal(100);
    term.advance_bytes("row\r\n".repeat(90));
    let mut history = JumpHistory::default();
    let view = frame(&term, 0).scrollback_view().unwrap();
    for offset in 0..70 {
        history.record(
            ScrollbackTarget::position(&term, 0, offset).unwrap(),
            &term,
            0,
            offset + 1,
        );
    }
    for offset in (7..=70).rev() {
        assert_eq!(
            history.navigate(&term, 0, offset, view, false),
            Some(offset - 1)
        );
    }
    assert_eq!(history.navigate(&term, 0, 6, view, false), None);
    assert_eq!(history.navigate(&term, 0, 6, view, true), Some(7));
    history.record(
        ScrollbackTarget::position(&term, 0, 7).unwrap(),
        &term,
        0,
        1,
    );
    assert_eq!(history.navigate(&term, 0, 1, view, true), None);
    assert_eq!(history.navigate(&term, 0, 1, view, false), Some(7));
}

#[test]
fn find_return_follows_live_or_a_stable_row_and_refuses_a_replaced_screen() {
    let mut term = terminal(8);
    let remember = |term: &Terminal, offset| super::ScrollbackTarget::position(term, 7, offset);
    let live = remember(&term, 0).unwrap();
    term.advance_bytes(LINES);
    let older = remember(&term, 2).unwrap();
    term.advance_bytes("\r\nG\r\nH");
    assert_eq!(live.offset(&term, 7), Some(0));
    assert_eq!(older.offset(&term, 7), Some(4));
    assert_eq!(older.offset(&term, 8), None);
    term.advance_bytes("\x1b[3J");
    term.advance_bytes(LINES);
    assert_eq!(older.offset(&term, 7), None);
    term.advance_bytes("\x1b[?1049h");
    assert!(remember(&term, 0).is_none());
}

#[test]
fn absent_history_alternate_screen_and_uncommitted_output_are_ineligible() {
    let mut disabled = terminal(0);
    disabled.advance_bytes(LINES);
    assert!(frame(&disabled, 1).scrollback_view().is_none());
    let mut term = terminal(4);
    assert!(frame(&term, 0).scrollback_view().is_none());
    term.advance_bytes(LINES);
    let view = frame(&term, 0).scrollback_view().unwrap();
    let target = view.target(Some(view.oldest));
    term.advance_bytes("\x1b[?2026h");
    assert_eq!(target.offset(&term, 0), None);
    term.advance_bytes("\x1b[?2026l");
    assert_eq!(target.offset(&term, 0), Some(3));
    term.advance_bytes("\x1b[?1049h");
    term.advance_bytes(LINES);
    assert!(frame(&term, 3).scrollback_view().is_none());
    assert_eq!(target.offset(&term, 0), None);
    term.advance_bytes("\x1b[?1049l");
    let restored = frame(&term, 0).scrollback_view().unwrap();
    assert!(!view.same_screen(&restored));
    assert_eq!(target.offset(&term, 0), None);
}

#[test]
fn remote_erase_invalidates_a_drag_even_after_history_regrows_at_the_same_size() {
    let mut term = terminal(8);
    term.advance_bytes(LINES);
    let original = frame(&term, 0);
    let view = original.scrollback_view().unwrap();
    let target = view.target(Some(view.live));
    let surviving_line = original.retained_rows(view.live, view.live).unwrap();
    term.advance_bytes("\x1b[3J");
    assert!(frame(&term, 0).scrollback_view().is_none());
    assert_eq!(target.offset(&term, 0), None);
    term.advance_bytes("\r\nG\r\nH\r\nI");
    let next = frame(&term, 0).scrollback_view().unwrap();
    assert_eq!(next.live - next.oldest, view.live - view.oldest);
    assert_eq!(next.oldest, view.live);
    assert!(!view.same_screen(&next));
    assert_eq!(target.offset(&term, 0), None);
    assert_eq!(next.target(Some(next.oldest)).offset(&term, 0), Some(3));
    // Erasing offscreen rows still preserves a UIA text range on a surviving live row.
    assert_eq!(surviving_line.scroll_offset(&term, 0, true), Some(3));
}

#[test]
fn a_target_never_applies_to_a_resized_reconnected_or_different_screen() {
    let mut term = terminal(8);
    term.advance_bytes(LINES);
    let view = frame(&term, 0).scrollback_view().unwrap();
    let target = view.target(Some(view.oldest));
    assert_eq!(target.offset(&term, 1), None);

    let mut other = terminal(8);
    other.advance_bytes(LINES);
    assert!(!view.same_screen(&frame(&other, 0).scrollback_view().unwrap()));
    assert_eq!(target.offset(&other, 0), None);

    term.resize(TerminalSize {
        cols: 8,
        rows: 2,
        ..size()
    });
    assert_eq!(target.offset(&term, 0), None);
    term.resize(size());
    let resized = frame(&term, 0).scrollback_view().unwrap();
    assert!(!view.same_screen(&resized));
    assert_eq!(target.offset(&term, 0), None);
    let before_reconnect = resized.target(None);
    term.reset_connection();
    term.advance_bytes(LINES);
    assert!(!resized.same_screen(&frame(&term, 0).scrollback_view().unwrap()));
    assert_eq!(before_reconnect.offset(&term, 0), None);
}

#[tokio::test]
async fn worker_publishes_pointer_and_accessibility_scrolls_and_rejects_a_cleared_target() {
    let session = Session::start_configured(Source::Demo, size(), false);
    let capture = async || {
        let (tx, rx) = oneshot::channel();
        session.input.send(Command::Capture(tx)).unwrap();
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap()
            .0
    };
    let accessible_scroll = |target, alive| {
        let (command, ack) = RangeScroll::viewport(target, Arc::new(AtomicBool::new(alive)));
        session.input.send(command).unwrap();
        ack.wait(Duration::from_secs(5))
    };
    session
        .input
        .send(Command::Paste("A\nB\nC\nD\nE\nF".into()))
        .unwrap();
    let live = capture().await;
    let original = live.scrollback_view().unwrap();
    session.input.send(Command::SetReadOnly(true)).unwrap();
    session
        .input
        .send(original.scroll_to(Some(original.oldest)))
        .unwrap();
    assert_eq!(capture().await.first_stable_row, original.live);
    assert_eq!(session.frames.load().first_stable_row, original.oldest);
    assert!(!accessible_scroll(original.target(None), false));
    assert_eq!(session.frames.load().first_stable_row, original.oldest);
    assert!(accessible_scroll(original.target(None), true));
    assert_eq!(session.frames.load().first_stable_row, original.live);

    session.input.send(Command::ClearScrollback).unwrap();
    assert!(capture().await.scrollback_view().is_none());
    session.input.send(Command::SetReadOnly(false)).unwrap();
    session
        .input
        .send(Command::Paste("\nG\nH\nI".into()))
        .unwrap();
    let current = capture().await.scrollback_view().unwrap();
    assert!(!original.same_screen(&current));
    session
        .input
        .send(original.scroll_to(Some(original.oldest)))
        .unwrap();
    capture().await;
    assert!(!accessible_scroll(
        original.target(Some(original.oldest)),
        true
    ));
    assert_eq!(session.frames.load().first_stable_row, current.live);
    assert!(accessible_scroll(
        current.target(Some(current.oldest)),
        true
    ));
    assert_eq!(session.frames.load().first_stable_row, current.oldest);
}

#[tokio::test]
async fn cancelled_and_stale_picker_removals_leave_the_current_mark_in_place() {
    let session = Session::start_configured(Source::Demo, size(), false);
    let (tx, rx) = oneshot::channel();
    session.input.send(Command::Capture(tx)).unwrap();
    rx.await.unwrap();
    let frame = session.frames.load();
    let screen = frame.bookmark_screen().unwrap();
    let mark = frame.bookmark_target().unwrap();
    let toggle = || {
        session
            .input
            .send(Command::ToggleScrollbackBookmark(mark))
            .unwrap()
    };
    let list = async || {
        let (reply, rx) = oneshot::channel();
        session
            .input
            .send(Command::ReadScrollbackBookmarks { screen, reply })
            .unwrap();
        rx.await.unwrap().unwrap()
    };
    let remove = |key, reply| {
        session
            .input
            .send(Command::EditScrollbackBookmark {
                screen,
                key,
                change: crate::session::BookmarkChange::Remove,
                reply,
            })
            .unwrap();
    };
    toggle();
    let old = list().await[0].key;
    let (tx, rx) = oneshot::channel();
    drop(rx);
    remove(old, tx);
    assert_eq!(list().await[0].key, old);
    toggle();
    toggle();
    let current = list().await[0].key;
    assert_ne!(old, current);
    let (tx, rx) = oneshot::channel();
    remove(old, tx);
    assert!(!rx.await.unwrap());
    assert_eq!(list().await[0].key, current);
    let (tx, rx) = oneshot::channel();
    remove(current, tx);
    assert!(rx.await.unwrap());
    assert!(list().await.is_empty());
}

#[tokio::test]
async fn worker_publishes_bookmark_toggles_and_jumps_in_a_read_only_pane() {
    let session = Session::start_configured(Source::Demo, size(), false);
    let barrier = async || {
        let (tx, rx) = oneshot::channel();
        session.input.send(Command::Capture(tx)).unwrap();
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap();
        session.frames.load()
    };
    session
        .input
        .send(Command::Paste("A\nB\nC\nD\nE\nF".into()))
        .unwrap();
    let view = barrier().await.scrollback_view().unwrap();
    session.input.send(Command::SetReadOnly(true)).unwrap();
    session
        .input
        .send(view.scroll_to(Some(view.oldest)))
        .unwrap();
    let mark = barrier().await.bookmark_target().unwrap();
    for expected in [true, false] {
        let cursor = crate::interaction::Point {
            row: view.oldest + 1,
            col: 0,
        };
        let target = session.frames.load().copy_bookmark_target(cursor).unwrap();
        let (reply, result) = oneshot::channel();
        session
            .input
            .send(Command::ToggleCopyBookmark(target, reply))
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(5), result)
                .await
                .unwrap()
                .unwrap()
        );
        assert_eq!(
            session
                .frames
                .load()
                .scrollback_bookmarks
                .contains(&cursor.row),
            expected
        );
    }
    session
        .input
        .send(Command::ToggleScrollbackBookmark(mark))
        .unwrap();
    assert_eq!(&*barrier().await.scrollback_bookmarks, &[view.oldest]);
    session.input.send(view.scroll_to(None)).unwrap();
    let jump = barrier().await.adjacent_bookmark(true).unwrap();
    session.input.send(Command::JumpViewport(jump)).unwrap();
    assert_eq!(barrier().await.first_stable_row, view.oldest);
    session
        .input
        .send(barrier().await.history_jump(false).unwrap())
        .unwrap();
    assert_eq!(barrier().await.scroll_offset, 0);
    session
        .input
        .send(barrier().await.history_jump(true).unwrap())
        .unwrap();
    assert_eq!(barrier().await.first_stable_row, view.oldest);
    session
        .input
        .send(Command::ToggleScrollbackBookmark(mark))
        .unwrap();
    assert!(barrier().await.scrollback_bookmarks.is_empty());
}
