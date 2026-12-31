use super::*;

fn terminal(cols: usize, rows: usize, limit: u32) -> Terminal {
    let (tx, _) = mpsc::unbounded_channel();
    create_with_profile(
        TerminalSize {
            cols,
            rows,
            ..Default::default()
        },
        tx,
        limit.try_into().unwrap(),
        Default::default(),
    )
}

fn rows(t: &Terminal) -> Vec<String> {
    t.screen()
        .physical_lines()
        .map(|row| row.as_str().trim_end().to_owned())
        .collect()
}

fn resize(t: &mut Terminal, cols: usize, rows: usize) {
    let size = t.get_size();
    t.resize(TerminalSize { cols, rows, ..size });
}

#[test]
fn archive_display_preserves_stable_rows_and_rendition_without_moving_the_cursor() {
    let mut t = terminal(12, 5, 10);
    t.advance_bytes("\x1b[31mFIRST\x1b[m\x1b[3;1H\x1b#6THIRD\x1b[5;9H");
    let before = Snapshot::capture(&t, None, 1, 0, String::new(), 0);

    t.advance_bytes("\x1b[?22J\x1b[22;1J");
    assert!(rows(&t)[0].starts_with("FIRST"));
    t.advance_bytes("\x1b[22J");
    assert_eq!(rows(&t), ["FIRST", "", "THIRD", "", "", "", "", ""]);
    assert_eq!((t.cursor_pos().x, t.cursor_pos().y), (8, 4));
    let history = Snapshot::capture(&t, None, 2, 3, String::new(), 0);
    assert_eq!(history.first_stable_row, before.first_stable_row);
    assert_eq!(
        history.rows[0].get_cell(0).unwrap().attrs().foreground(),
        wezterm_term::color::ColorAttribute::PaletteIndex(1),
    );
    assert!(history.rows[2].is_double_width());
    t.advance_bytes("\x1b[22J");
    assert_eq!(t.screen().scrollback_rows(), 8);
}

#[test]
fn archive_display_obeys_the_history_limit_and_clears_regional_and_alternate_screens() {
    let mut t = terminal(12, 4, 1);
    t.advance_bytes("FIRST\r\nLAST\x1b[22J");
    assert_eq!(rows(&t), ["LAST", "", "", "", ""]);
    assert_eq!(t.screen().phys_to_stable_row_index(0), 1);

    t.advance_bytes("\x1b[?1049h\x1b[HALT\x1b[22J");
    assert_eq!(rows(&t), ["", "", "", ""]);
    t.advance_bytes("\x1b[?1049l");
    for margins in ["\x1b[2;4r", "\x1b[1;3r"] {
        t.advance_bytes(format!("{margins}\x1b[HREGION\x1b[22J"));
        assert_eq!(rows(&t), ["LAST", "", "", "", ""]);
        assert_eq!(t.screen().phys_to_stable_row_index(0), 1);
    }
}

#[test]
fn unscroll_consumes_newest_history_rows_in_order_without_moving_the_cursor() {
    let mut t = terminal(5, 5, 10);
    t.advance_bytes("0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n\x1b[3;2H");
    let before = Snapshot::capture(&t, None, 1, 0, String::new(), 0);
    let old_rows = before.retained_rows(2, 6).unwrap();
    assert_eq!(before.scroll_offset, 0);
    assert_eq!(t.screen().phys_row(0), 2);

    t.advance_bytes("\x1b[0+T\x1b[1;2+T");
    assert_eq!(t.screen().row_epoch(), before.row_epoch);
    assert_eq!(t.screen().phys_row(0), 2);
    t.advance_bytes("\x1b[+T");
    assert_eq!(rows(&t), ["0", "1", "2", "3", "4", "5"]);
    assert_eq!(t.screen().visible_row_to_stable_row(0), 1);
    t.advance_bytes("\x1b[1+T");
    assert_eq!(rows(&t), ["0", "1", "2", "3", "4"]);
    assert_eq!((t.cursor_pos().x, t.cursor_pos().y), (1, 2));
    assert_eq!(t.unscrolled_rows(), 2);
    let restored = Snapshot::capture(&t, Some(&before), 2, 0, String::new(), 0);
    assert!(!old_rows.matches_visible(&restored));
}

#[test]
fn unscroll_honors_scroll_regions_and_fills_missing_history_with_blanks() {
    let mut t = terminal(8, 4, 10);
    t.advance_bytes("0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\x1b[1;2r\x1b[3+T");
    assert_eq!(rows(&t), ["0", "1", "5", "6"]);
    assert_eq!(t.unscrolled_rows(), 3);

    t.advance_bytes("\x1b[r\x1b[4;1H\r\n\x1b[2;3r\x1b[1000000+T");
    assert_eq!(rows(&t), ["0", "1", "", "", ""]);
    t.advance_bytes("\x1b[?1049h\x1b[r\x1b[HALT\x1b[+T");
    assert_eq!(rows(&t), ["", "ALT", "", ""]);
    t.advance_bytes("\x1b[?1049l\x1b[r\x1b[3+T");
    assert_eq!(rows(&t), ["", "", "0", "1"]);
    assert_eq!(t.unscrolled_rows(), 4);
}

#[test]
fn oversized_unscroll_uses_all_available_history_when_it_exceeds_the_screen_height() {
    let mut t = terminal(5, 3, 10);
    t.advance_bytes("0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\x1b[1000000+T");
    assert_eq!(rows(&t), ["0", "1", "2"]);
    assert_eq!(t.unscrolled_rows(), 5);
}

#[test]
fn unscroll_keeps_command_output_attached_to_surviving_rows() {
    let mut t = terminal(12, 4, 10);
    t.advance_bytes(concat!(
        "old\r\n",
        "\x1b]133;C\x07one\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07drop\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07keep\x1b]133;D;0\x07\r\n",
        "next",
    ));
    let markers: Vec<_> = t.screen().command_output_rows().collect();
    assert_eq!(markers.len(), 3);
    t.advance_bytes("\x1b[1;2r\x1b[+T");
    assert_eq!(rows(&t), ["old", "one", "keep", "next"]);
    assert_eq!(
        t.screen().command_output_rows().collect::<Vec<_>>(),
        [markers[0], (markers[2].0, markers[2].1 - 1)],
    );
}

#[test]
fn unscroll_with_horizontal_margins_keeps_full_history_rows_intact() {
    let mut t = terminal(8, 3, 10);
    t.advance_bytes("HISTORY\r\nabcdef\r\nghijkl\r\nmnopqr\x1b[?69h\x1b[2;5s\x1b[+T");
    assert_eq!(rows(&t), ["HISTORY", "a    f", "gbcdel", "mhijkr"]);
    assert_eq!(t.unscrolled_rows(), 0);
}

#[test]
fn retained_rows_validate_every_row_and_clamp_alignment_after_eviction() {
    let mut t = terminal(20, 4, 4);
    t.advance_bytes("a\r\nb\r\nc\r\nd");
    let frame = Snapshot::capture(&t, None, 1, 0, String::new(), 0);
    let all = frame.retained_rows(0, 3).unwrap();
    let middle = all.slice(1, 2).unwrap();
    assert!(all.slice(-1, 0).is_none());
    assert!(middle.slice(1, 3).is_none());
    assert!(all.slice(2, 1).is_none());
    assert!(all.matches_visible(&frame));
    // Appending enough lines to evict row 0 keeps rows 1 and 2 intact.
    t.advance_bytes("\r\ne\r\nf\r\ng\r\nh\r\ni");
    let live = Snapshot::capture(&t, None, 2, 0, String::new(), 0);
    assert_eq!(live.oldest_stable_row, 1);
    assert!(!middle.matches_visible(&live));
    assert_eq!(all.scroll_offset(&t, 0, true), None);
    assert_eq!(middle.scroll_offset(&t, 0, true), Some(4));
    assert_eq!(middle.scroll_offset(&t, 0, false), Some(4));
    let historical = Snapshot::capture(&t, None, 3, 3, String::new(), 0);
    assert!(middle.matches_visible(&historical)); // Only row 2 overlaps.
    assert!(!all.matches_visible(&historical)); // Its first row was evicted.
    assert_eq!(middle.scroll_offset(&t, 1, true), None);

    let current = live.retained_rows(5, 8).unwrap();
    t.advance_bytes("\x1b[2;1H!"); // Change an interior row, leaving both endpoints intact.
    assert_eq!(current.scroll_offset(&t, 0, true), None);
    assert!(
        current
            .slice(5, 5)
            .unwrap()
            .scroll_offset(&t, 0, true)
            .is_some()
    );
    let rewritten = Snapshot::capture(&t, None, 4, 0, String::new(), 0);
    assert!(!current.matches_visible(&rewritten));
}

#[test]
fn retained_ranges_and_snapshots_distinguish_a_wrap_change_on_identical_text() {
    let mut t = terminal(4, 2, 4);
    t.advance_bytes("abcd\r\nxy");
    let mut frame = Snapshot::capture(&t, None, 1, 0, String::new(), 0);
    assert!(!frame.rows[0].last_cell_was_wrapped());
    for (wrapped, revision_delta) in [(true, 0), (false, 1)] {
        let retained = frame.retained_rows(0, 1).unwrap();
        let other = retained.slice(1, 1).unwrap();
        let seqno = frame.rows[0].current_seqno() + revision_delta;
        t.screen_mut()
            .line_mut(0)
            .set_last_cell_was_wrapped(wrapped, seqno);
        let next = Snapshot::capture(&t, Some(&frame), 2, 0, String::new(), 0);
        assert_eq!(next.rows[0].as_str(), frame.rows[0].as_str());
        assert_eq!(next.rows[0].current_seqno(), seqno);
        assert_eq!(next.rows[0].last_cell_was_wrapped(), wrapped);
        assert_eq!(next.row_is_wrapped(0), wrapped);
        assert!(!next.same_presentation(&frame));
        assert!(!retained.matches_visible(&next));
        assert_eq!(retained.scroll_offset(&t, 0, true), None);
        assert!(other.matches_visible(&next));
        assert_eq!(other.scroll_offset(&t, 0, true), Some(0));
        frame = next;
    }
}

#[test]
fn retained_rows_keep_live_rows_across_clear_and_reject_reused_coordinates() {
    let mut t = terminal(20, 3, 4);
    let capture = |t: &Terminal| {
        let f = Snapshot::capture(t, None, 1, 0, String::new(), 0);
        f.retained_rows(f.first_stable_row, f.first_stable_row)
            .unwrap()
    };
    t.advance_bytes("1\r\n2\r\n3\r\n4");
    let oldest = Snapshot::capture(&t, None, 1, usize::MAX, String::new(), 0);
    let removed = oldest.retained_rows(0, 0).unwrap();
    let mixed = oldest.retained_rows(0, 1).unwrap();
    let surviving = capture(&t);
    t.advance_bytes("\x1b[3J");
    assert_eq!(removed.scroll_offset(&t, 0, true), None);
    assert_eq!(mixed.scroll_offset(&t, 0, true), None);
    assert_eq!(surviving.scroll_offset(&t, 0, true), Some(0));
    assert!(surviving.matches_visible(&Snapshot::capture(&t, None, 1, 0, String::new(), 0)));
    let before = capture(&t);
    resize(&mut t, 18, 3);
    resize(&mut t, 20, 3);
    assert_eq!(before.scroll_offset(&t, 0, true), None);
    let before = capture(&t);
    t.advance_bytes("\x1b[?1049h");
    assert_eq!(before.scroll_offset(&t, 0, true), None);
    let alt = capture(&t);
    assert_eq!(alt.scroll_offset(&t, 0, false), Some(0));
    t.advance_bytes("\x1b[?1049l");
    assert_eq!(before.scroll_offset(&t, 0, true), None);
    assert_eq!(alt.scroll_offset(&t, 0, true), None);
    let before = capture(&t);
    t.advance_bytes("\x1bc");
    assert_eq!(before.scroll_offset(&t, 0, true), None);
    let before = capture(&t);
    t.reset_connection();
    assert_eq!(before.scroll_offset(&t, 0, true), None);
    let before = capture(&t);
    let other = terminal(20, 3, 4);
    assert_eq!(before.scroll_offset(&other, 0, true), None);
}

#[test]
fn scrollback_limit_evicts_physical_rows_and_preserves_their_stable_indices() {
    for limit in [0, 1, 4, u32::from(ScrollbackLines::MAX)] {
        let mut term = terminal(12, 2, limit);
        let count = limit as usize + 6;
        for i in 0..count {
            term.advance_bytes(format!("row{i}\r\n"));
        }
        let screen = term.screen();
        let oldest = (count + 1 - (2 + limit as usize)) as isize;
        assert_eq!(screen.scrollback_rows(), 2 + limit as usize);
        assert_eq!(screen.phys_to_stable_row_index(0), oldest);
        assert_eq!(screen.stable_row_to_phys(oldest - 1), None);
        assert_eq!(screen.stable_row_to_phys(oldest), Some(0));
        assert_eq!(
            screen.physical_lines().next().unwrap().as_str().trim_end(),
            format!("row{oldest}")
        );
        let oldest_view = Snapshot::capture(&term, None, 1, usize::MAX, String::new(), 0);
        assert_eq!(oldest_view.scroll_offset, limit as usize);
        assert_eq!(oldest_view.first_stable_row, oldest);
    }
}

#[test]
fn scrollback_limit_applies_immediately_to_width_reflow_and_keeps_the_cursor_row() {
    for (limit, expected) in [
        (0, vec!["qrst", "uvwx", ""]),
        (2, vec!["ijkl", "mnop", "qrst", "uvwx", ""]),
    ] {
        let mut term = terminal(12, 3, limit);
        term.advance_bytes("abcdefghijkl\r\nmnopqrstuvwx\r\n");
        resize(&mut term, 4, 3);
        assert_eq!(rows(&term), expected);
        assert_eq!(term.screen().phys_row(0), limit as usize);
        assert_eq!(
            term.screen().phys_to_stable_row_index(0),
            4 - limit as isize
        );
        assert_eq!(term.cursor_pos().y, 2);
        term.advance_bytes("now");
        assert_eq!(rows(&term).last().unwrap(), "now");
        resize(&mut term, 12, 3);
        assert!(term.screen().phys_row(0) <= limit as usize);
        assert!(rows(&term).iter().any(|line| line == "now"));
    }
    // Clearing the continuation and moving back above it leaves a wrap marker
    // on the last retained row after resize prunes the unused blank tail.
    let mut term = terminal(4, 2, 0);
    term.advance_bytes("abcde\x1b[2;1H\x1b[2K\x1b[H");
    resize(&mut term, 2, 2);
    assert_eq!(rows(&term), ["ab", "cd"]);
}

#[test]
fn scrollback_limit_survives_height_changes_alt_screen_and_transport_reset() {
    for conpty in [false, true] {
        let mut term = terminal(8, 4, 1);
        if conpty {
            term.enable_conpty_quirks();
        }
        term.advance_bytes("A\r\nB\r\nC\r\nD");
        resize(&mut term, 8, 2);
        assert_eq!(rows(&term), ["B", "C", "D"]);
        assert_eq!(term.screen().phys_to_stable_row_index(0), 1);
        term.advance_bytes("\x1b[?1049h\x1b[H1\r\n2\r\n3\r\n4");
        assert_eq!(term.screen().phys_row(0), 0);
        let before = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        resize(&mut term, 8, 1);
        assert_eq!(rows(&term), ["4"]);
        let after = Snapshot::capture(&term, Some(&before), 2, 0, String::new(), 0);
        assert_eq!(after.rows[0].as_str().trim_end(), "4");
        assert_eq!(after.first_stable_row, before.first_stable_row + 1);
        resize(&mut term, 8, 2);
        assert_eq!(term.screen().phys_row(0), 0);
        term.advance_bytes("\x1b[?1049l");
        assert!(term.screen().phys_row(0) <= 1);
        assert!(rows(&term).iter().all(|line| !line.contains('4')));
    }
    for (limit, expected) in [(0, vec!["", ""]), (1, vec!["last", "", ""])] {
        let mut term = terminal(8, 2, limit);
        term.advance_bytes("first\r\nlast");
        term.reset_connection();
        assert_eq!(rows(&term), expected);
        term.advance_bytes("new");
        assert_eq!(
            term.screen()
                .physical_lines()
                .nth(term.screen().phys_row(0))
                .unwrap()
                .as_str()
                .trim_end(),
            "new"
        );
    }
}

#[test]
fn command_context_covers_running_and_completed_output_and_excludes_the_next_row() {
    let mut term = terminal(20, 4, 20);
    term.advance_bytes(concat!(
        "\x1b]133;C;cmdline_url=build%0A%20%20logs\x07",
        "zero\r\none\r\ntwo\r\nthree\r\nfour\r\nfive\r\n",
    ));
    let live = term.screen().visible_row_to_stable_row(0);
    let middle = Snapshot::capture(&term, None, 1, (live - 1) as usize, String::new(), 0);
    assert_eq!(
        middle
            .command_context
            .as_ref()
            .map(|context| (context.start, context.label.as_ref())),
        Some((0, "build logs"))
    );
    assert_eq!(
        middle.command_context_target().unwrap().offset(&term, 0),
        Some(live as usize)
    );
    assert!(
        Snapshot::capture(&term, None, 1, 0, String::new(), 0)
            .command_context
            .is_none()
    );
    assert!(term.command_context(0).is_none());

    term.advance_bytes("\x1b]133;D;0\x07outside\r\nlater\r\nnext\r\nlast\r\n");
    assert_eq!(term.command_context(5), Some((0, "build\n  logs")));
    assert!(term.command_context(6).is_none());
    term.advance_bytes("\x1b[?1049h");
    assert!(term.command_context(1).is_none());
    term.advance_bytes("\x1b[?1049l");
    assert!(term.command_context(1).is_some());

    for _ in 0..30 {
        term.advance_bytes("new\r\n");
    }
    assert!(
        middle
            .command_context_target()
            .unwrap()
            .offset(&term, 0)
            .is_none()
    );
}

#[test]
fn command_context_remaps_both_output_boundaries_on_reflow() {
    let mut term = terminal(24, 4, 30);
    term.advance_bytes(concat!(
        "heading\r\n",
        "\x1b]633;E;build\x07\x1b]633;C\x07",
        "abcdefghijklmnopqrstuv\r\nsecond-line\r\n",
        "\x1b]633;D;2\x07OUTSIDE\r\nmore\r\nlast\r\n",
    ));
    let id = term.last_command().unwrap().id;
    assert_eq!(term.command_context(2), Some((1, "build")));
    assert!(term.command_context(3).is_none());
    resize(&mut term, 8, 4);
    let start = term.command_output_row(id).unwrap();
    let outside = term
        .screen()
        .physical_lines()
        .enumerate()
        .find(|(_, line)| line.as_str().starts_with("OUTSIDE"))
        .map(|(index, _)| term.screen().phys_to_stable_row_index(index))
        .unwrap();
    assert_eq!(term.command_context(start + 1), Some((start, "build")));
    assert_eq!(term.command_context(outside - 1), Some((start, "build")));
    assert!(term.command_context(outside).is_none());
}

#[test]
fn erasing_output_invalidates_command_context_and_preserves_the_earlier_jump() {
    let mut term = terminal(16, 5, 10);
    term.advance_bytes(
        "\x1b]633;E;compile\x07\x1b]633;C\x07start\r\nmiddle\r\nlast\r\n\x1b]633;D;0\x07",
    );
    let id = term.last_command().unwrap().id;
    assert_eq!(term.command_context(1), Some((0, "compile")));
    term.advance_bytes("\x1b[2;1H\x1b[2K");
    assert!(term.command_context(1).is_none());
    assert!(term.command_context(2).is_none());
    assert_eq!(term.command_output_row(id), Some(0));
}

#[test]
fn command_on_row_selects_the_exact_visible_output_not_the_viewport_default() {
    let mut term = terminal(20, 4, 32);
    term.advance_bytes(concat!(
        "\x1b]133;C\x07old\r\ncontinued\r\n\x1b]133;D;7\x07",
        "gap\r\n",
        "\x1b]133;C\x07a\x1b]133;D;0\x07\x1b]133;C\x07b\x1b]133;D;0\x07\r\n",
        "tail"
    ));
    let capture = |term: &Terminal, offset| {
        let mut frame = Snapshot::capture(term, None, 0, offset, String::new(), 0);
        frame.connection_generation = 5;
        frame
    };
    let live = capture(&term, 0);
    assert_eq!(live.command_in_view().unwrap().id, 3);
    assert!(live.command_on_row(0).is_none());
    let older = live.command_on_row(1).unwrap();
    assert_eq!((older.id, older.generation), (1, 5));
    assert!(live.command_on_row(2).is_none());
    assert_eq!(live.command_on_row(3).unwrap().id, 3);
    let scrolled = capture(&term, 1);
    assert_eq!(scrolled.command_in_view(), Some(older));
    assert_eq!(scrolled.command_on_row(0), Some(older));
    assert_eq!(scrolled.command_on_row(3).unwrap().id, 3);
    term.advance_bytes(b"\x1b[?1049h");
    assert!(capture(&term, 0).command_on_row(1).is_none());
}

fn find_frame(term: &Terminal, search: &crate::search::Search) -> Snapshot {
    let mut frame = Snapshot::capture(term, None, 0, 0, String::new(), 0);
    frame.connection_generation = 5;
    frame.search = search.snapshot_for_frame(&frame, term);
    frame
}

fn find_command(term: &Terminal, query: &str) -> Option<crate::events::CommandLink> {
    let mut search = crate::search::Search::default();
    search.configure(query.into(), false, term, 0);
    let frame = find_frame(term, &search);
    assert!(frame.search.as_ref().unwrap().line_target.is_some());
    frame.command_for_find_match()
}

#[test]
fn find_match_uses_the_exact_cells_between_prompts_and_adjacent_commands() {
    let mut term = terminal(24, 4, 32);
    term.advance_bytes(concat!(
        "$ \x1b]133;C\x07Left\x1b]133;D;7\x07",
        "\x1b]133;C\x07right\x1b]133;D;0\x07> ",
    ));
    let left = find_command(&term, "LEFT").unwrap();
    assert_eq!((left.id, left.generation), (1, 5));
    assert_eq!(find_command(&term, "right").unwrap().id, 2);
    for query in ["$ ", "$ L", "tR", "t>", ">"] {
        assert!(find_command(&term, query).is_none(), "{query}");
    }
}

#[test]
fn find_match_follows_soft_wraps_and_offscreen_hits_but_not_stale_scans() {
    let mut term = terminal(8, 3, 32);
    term.advance_bytes(concat!(
        "$ \x1b]133;C\x07abcdefghij\x1b]133;D;0\x07\r\n",
        "one\r\ntwo\r\nthree"
    ));
    let mut search = crate::search::Search::default();
    search.configure_with_mode("f.hij".into(), true, true, &term, 0);
    let frame = find_frame(&term, &search);
    assert!(frame.command_in_view().is_none());
    assert_eq!(frame.command_for_find_match().unwrap().id, 1);
    term.advance_bytes("!");
    assert!(
        find_frame(&term, &search)
            .command_for_find_match()
            .is_none()
    );
    assert_eq!(find_command(&term, "fghij").unwrap().id, 1);
    for _ in 0..64 {
        term.advance_bytes("\x1b]133;C\x07\x1b]133;D;0\x07");
    }
    assert!(find_command(&term, "fghij").is_none());
}

#[test]
fn find_match_accepts_a_capped_list_but_requires_the_complete_selected_text() {
    let mut term = terminal(128, 4, 128);
    term.advance_bytes(format!(
        "\x1b]133;C\x07{}\x1b]133;D;0\x07",
        "x".repeat(10_001)
    ));
    let mut search = crate::search::Search::default();
    search.configure("x".into(), true, &term, 0);
    let mut frame = find_frame(&term, &search);
    assert!(frame.search.as_ref().unwrap().truncated);
    assert_eq!(frame.command_for_find_match().unwrap().id, 1);
    frame.search.as_mut().unwrap().matched_text = Some(crate::search::MatchText::TooLong);
    assert!(frame.command_for_find_match().is_none());
}

#[test]
fn find_match_refuses_rewritten_overlapping_and_unfinished_captures() {
    let mut term = terminal(20, 3, 32);
    term.advance_bytes("\x1b]133;C\x07abcde\x1b]133;D;0\x07\rXYZ");
    assert!(find_command(&term, "XYZ").is_none());
    term.advance_bytes("\r\x1b]133;C\x07abc\x1b]133;D;0\x07");
    assert!(find_command(&term, "abc").is_none());
    assert!(find_command(&term, "bcd").is_none());
    term.advance_bytes("\r\n\x1b]133;C\x07running");
    assert!(find_command(&term, "running").is_none());
    term.advance_bytes("\x1b[?1049h\x1b[Habcde");
    assert!(find_command(&term, "abcde").is_none());
}

#[test]
fn command_in_view_follows_visible_output_spans_and_never_falls_back_offscreen() {
    let mut term = terminal(18, 3, 32);
    term.advance_bytes(concat!(
        "\x1b]133;C\x07start\r\nmiddle\r\nend\r\n\x1b]133;D;9\x07",
        "gap1\r\ngap2\r\ngap3\r\n",
        "\x1b]133;C\x07first\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07second\x1b]133;D\x07\r\n"
    ));
    let capture = |term: &Terminal, top: isize| {
        let live = term.screen().visible_row_to_stable_row(0);
        let mut frame = Snapshot::capture(term, None, 0, live.abs_diff(top), String::new(), 0);
        frame.connection_generation = 3;
        frame
    };
    let id = |top| capture(&term, top).command_in_view().map(|link| link.id);
    assert_eq!(id(1), Some(1));
    assert_eq!(id(2), Some(1));
    assert_eq!(id(3), None);
    assert_eq!(id(4), Some(2));
    assert_eq!(id(5), Some(2));
    assert_eq!(id(6), Some(3));
    assert_eq!(capture(&term, 1).command_in_view().unwrap().generation, 3);
    term.advance_bytes(b"\x1b[?1049h");
    assert!(capture(&term, 0).command_in_view().is_none());
    term.advance_bytes(b"\x1b[?1049l\r\none\r\ntwo\r\nthree");
    assert!(
        Snapshot::capture(&term, None, 0, 0, String::new(), 0)
            .command_in_view()
            .is_none()
    );
}

#[test]
fn command_output_jumps_cover_every_status_without_prompts_or_duplicate_stops() {
    let mut term = terminal(20, 3, 36);
    term.advance_bytes(concat!(
        "header\r\n",
        "\x1b]133;C\x07first\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07a\x1b]133;D;1\x07\x1b]133;C\x07b\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07unknown\x1b]133;D\x07\r\n",
        "intervening\r\ntext\r\n",
        "\x1b]133;C\x07new\x1b]133;D;0\x07\r\n"
    ));
    let live = Snapshot::capture(&term, None, 0, 0, String::new(), 0);
    let top = live.first_stable_row;
    let at =
        |row: isize| Snapshot::capture(&term, Some(&live), 0, top.abs_diff(row), String::new(), 0);
    let jump = |frame: &Snapshot, older| frame.adjacent_command_output(older)?.offset(&term, 0);
    assert_eq!(jump(&live, true), Some(top.abs_diff(3)));
    assert_eq!(jump(&live, false), None);
    assert_eq!(jump(&at(3), false), Some(0));
    assert_eq!(jump(&at(3), true), Some(top.abs_diff(2)));
    assert_eq!(jump(&at(2), true), Some(top.abs_diff(1)));
    assert_eq!(jump(&at(2), false), Some(top.abs_diff(3)));
    assert_eq!(jump(&at(1), true), None);
    assert_eq!(jump(&at(1), false), Some(top.abs_diff(2)));
    assert!(Arc::ptr_eq(
        &at(1).command_output_spans,
        &live.command_output_spans
    ));
    let target = live.adjacent_command_output(true).unwrap();
    assert_eq!(target.offset(&term, 1), None);
    resize(&mut term, 8, 3);
    assert_eq!(target.offset(&term, 0), None);
    let resized = Snapshot::capture(&term, Some(&live), 0, 0, String::new(), 0);
    let row = term.command_output_row(4).unwrap();
    assert_eq!(
        resized
            .adjacent_command_output(true)
            .unwrap()
            .offset(&term, 0),
        Some(resized.first_stable_row.abs_diff(row))
    );
    term.advance_bytes(b"\x1b[?1049h");
    let alt = Snapshot::capture(&term, Some(&resized), 0, 0, String::new(), 0);
    assert!(alt.adjacent_command_output(true).is_none());
    assert!(alt.adjacent_command_output(false).is_none());
}

#[test]
fn output_jump_rejects_a_retired_command_even_when_the_row_is_retained() {
    let mut term = terminal(20, 3, 36);
    term.advance_bytes(b"\x1b]133;C\x07old\x1b]133;D;0\x07\r\na\r\nb\r\nc");
    let live = Snapshot::capture(&term, None, 0, 0, String::new(), 0);
    let target = live.adjacent_command_output(true).unwrap();
    assert!(target.offset(&term, 0).is_some());
    for _ in 0..64 {
        term.advance_bytes(b"\x1b]133;C\x07\x1b]133;D;0\x07");
    }
    assert!(term.screen().stable_row_to_phys(0).is_some());
    assert_eq!(target.offset(&term, 0), None);
    let now = Snapshot::capture(&term, Some(&live), 0, 0, String::new(), 0);
    assert!(now.adjacent_command_output(true).is_none());
}

#[test]
fn failed_command_marks_follow_retained_output_only() {
    let mut term = terminal(16, 3, 36);
    let capture = |term: &Terminal, previous: Option<&Snapshot>, offset| {
        Snapshot::capture(term, previous, 0, offset, String::new(), 0)
    };
    term.advance_bytes(concat!(
        "a long heading\r\n",
        "\x1b]133;C\x07failed-a\x1b]133;D;9\x07\r\n",
        "\x1b]133;C\x07okay\x1b]133;D;0\x07\r\n",
        "\x1b]133;C\x07unknown\x1b]133;D\x07\r\n",
        "\x1b]133;C\x07failed-b\x1b]133;D;1\x07\r\n",
        "more output\r\nsecond line\r\nlast line\r\n"
    ));
    let live = capture(&term, None, 0);
    assert_eq!(&*live.failed_command_rows, &[1, 4]);
    let (view, second) = live.adjacent_failed_command(true).unwrap();
    assert_eq!(second, 4);
    assert!(live.adjacent_failed_command(false).is_none());
    let at_second = capture(&term, Some(&live), view.live.abs_diff(second));
    assert_eq!(at_second.adjacent_failed_command(true).unwrap().1, 1);
    let first = capture(&term, Some(&at_second), view.live.abs_diff(1));
    assert_eq!(first.adjacent_failed_command(false).unwrap().1, second);
    assert!(first.adjacent_failed_command(true).is_none());
    assert!(Arc::ptr_eq(
        &first.failed_command_rows,
        &live.failed_command_rows
    ));

    resize(&mut term, 8, 3);
    let reflowed = capture(&term, Some(&live), 0);
    let start = term.screen().phys_to_stable_row_index(0);
    let expected: Vec<_> = rows(&term)
        .iter()
        .enumerate()
        .filter(|(_, text)| text.starts_with("failed-"))
        .map(|(row, _)| start + row as isize)
        .collect();
    assert_ne!(expected, [1, 4]);
    assert_eq!(&*reflowed.failed_command_rows, expected);
    term.advance_bytes(b"\x1b[?1049h");
    assert!(
        capture(&term, Some(&reflowed), 0)
            .failed_command_rows
            .is_empty()
    );
    term.advance_bytes(b"\x1b[?1049l");
    assert_eq!(&*capture(&term, None, 0).failed_command_rows, expected);
    term.advance_bytes(b"\x1b[3J");
    assert!(
        capture(&term, Some(&reflowed), 0)
            .failed_command_rows
            .is_empty()
    );
    assert_eq!(term.command_history().len(), 4);
}

#[test]
fn scrollback_reflow_keeps_only_command_markers_on_retained_rows() {
    let mut term = terminal(12, 3, 1);
    term.advance_bytes("old1\r\nold2\r\nold3\r\nabcdefghijkl\r\nmnopqrstuvwx\r\n\x1b]133;C\x07ok");
    assert_eq!(term.screen().phys_to_stable_row_index(0), 2);
    resize(&mut term, 4, 3);
    assert_eq!(rows(&term), ["mnop", "qrst", "uvwx", "ok"]);
    assert_eq!(term.screen().phys_to_stable_row_index(0), 6);
    term.advance_bytes("\x1b]133;D;0\x07");
    assert_eq!(term.last_command().unwrap().output.as_deref(), Ok("ok"));

    let mut term = terminal(12, 3, 1);
    term.advance_bytes("\x1b]133;C\x07abcdefghijkl\r\nmnopqrstuvwx\r\nok");
    resize(&mut term, 4, 3);
    term.advance_bytes("\x1b]133;D;0\x07");
    assert_eq!(
        term.last_command().unwrap().output.as_deref(),
        Err(&"Command output left scrollback")
    );
}
