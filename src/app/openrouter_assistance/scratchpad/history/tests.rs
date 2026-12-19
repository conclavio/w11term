use super::*;

fn origin() -> clipboard_paste::Origin {
    clipboard_paste::Origin {
        pane: 5,
        group: 2,
        connection: 7,
    }
}

fn command(id: u64, text: &str) -> Arc<CompletedCommand> {
    Arc::new(CompletedCommand {
        id,
        start_token: None,
        finished_at: std::time::Instant::now(),
        timing: Default::default(),
        command: Some("df --private-option".into()),
        reported_directory: Some("/private/folder".into()),
        exit_code: Some(7),
        output: Ok(text.into()),
    })
}

#[test]
fn inspecting_the_original_neither_restores_secrets_nor_extends_shell_history() {
    let original = command(7, "first reading");
    let mut row = results::Entry::capture(&original, false, 4096).unwrap();
    row.text = "reviewed".into();
    let mut history = Captures::from([original.clone()]);
    assert_eq!(row.shell_id(), Some(7));
    assert!(Arc::ptr_eq(
        &row.retained_shell(&history).unwrap(),
        &original
    ));
    assert_eq!(row.full_text(), "reviewed");
    history.clear();
    assert!(row.retained_shell(&history).is_none());
    history.push_back(command(7, "replacement"));
    assert!(row.retained_shell(&history).is_none());
    let weak = Arc::downgrade(&original);
    drop(original);
    assert!(weak.upgrade().is_none());
    assert!(row.retained_shell(&history).is_none());
    assert_eq!(row.full_text(), "reviewed");
}

#[test]
fn scratchpad_save_uses_only_the_checked_edits_at_the_reviewed_revision() {
    let mut pad = State::default();
    assert!(pad.save_snapshot(&pad.revision).is_none());
    for id in 1..=3 {
        let entry = results::Entry::capture(&command(id, "sensitive"), true, 4096).unwrap();
        pad.results.entries.push(entry);
    }
    pad.results.entries[0].text = "edited\rone".into();
    pad.results.entries[1].included = false;
    pad.results.entries[2].text = "edited three".into();
    let expected = pad.results.combined(4096).unwrap();
    let version = pad.revision.clone();
    let snapshot = pad.save_snapshot(&version).unwrap();
    pad.results.entries[0].text = "after click".into();
    pad.invalidate_results();
    assert!(pad.save_snapshot(&version).is_none());
    let mut output = Vec::new();
    snapshot.write_to(&mut output).unwrap();
    assert_eq!(expected, "edited\none\n\nedited three");
    assert_eq!(output, expected.as_bytes());
    pad.results.entries[0].text.clear();
    assert!(pad.save_snapshot(&pad.revision).is_none());
}

#[test]
fn history_shortcut_pins_only_the_exact_capture_and_keeps_shell_order() {
    let pad = State::default();
    let history = Captures::from([
        command(1, "first"),
        command(2, "chosen"),
        command(3, "latest"),
    ]);
    let mut picker = Picker::new(origin(), &pad, &history);
    // The command text and exit status are identical for all three entries.
    assert!(!picker.preselect(&pad.results, &Arc::downgrade(&command(2, "replacement"))));
    assert!(picker.preselect(&pad.results, &Arc::downgrade(&history[1])));
    assert_eq!(picker.display_rows(), [1, 0, 2]);
    assert_eq!(picker.selected, [1]);
    assert!(!picker.include_lines);
    picker.filter("absent".into(), false);
    assert!(picker.display_rows().is_empty());
    picker.filter(String::new(), false);
    assert_eq!(picker.display_rows(), [1, 0, 2]);
    picker.select(&pad.results, 0, true);
    let items = picker.collect(&pad, origin(), &history, 4096).unwrap();
    assert_eq!(items.len(), 2);
    assert!(items[0].text.contains("chosen"));
    assert!(items[1].text.contains("latest"));
    assert!(items.iter().all(|row| !row.text.contains("private")));
    let replaced = Captures::from([command(2, "replacement"), history[2].clone()]);
    assert!(picker.collect(&pad, origin(), &replaced, 4096).is_err());
}

#[test]
fn preselection_cannot_duplicate_an_import_or_select_missing_output() {
    let mut pad = State::default();
    let mut history = Captures::from([command(1, "first"), command(2, "")]);
    Arc::get_mut(&mut history[1]).unwrap().output = Err("evicted");
    pad.results
        .entries
        .push(results::Entry::capture(&history[0], false, 4096).unwrap());
    let mut picker = Picker::new(origin(), &pad, &history);
    assert!(picker.preselect(&pad.results, &Arc::downgrade(&history[0])));
    assert!(!picker.preselect(&pad.results, &Arc::downgrade(&history[1])));
    assert!(picker.selected.is_empty());
    assert_eq!(picker.pinned, [1]);
}

#[test]
fn pinned_pair_compares_only_exact_edits_in_reference_order() {
    let history = Captures::from([
        command(1, "first command"),
        command(2, "unrelated"),
        command(3, "sensitive reading"),
    ]);
    let mut pad = State::default();
    for i in [1, 2] {
        pad.results
            .entries
            .push(results::Entry::capture(&history[i], false, 4096).unwrap());
    }
    let ticket = pad.results.capture_ticket(3).unwrap().clone();
    pad.results.edit(&ticket, "reviewed baseline".into());
    pad.results.entries[1].included = false;

    // The newer command is the reference. Reuse its local copy and import
    // just the other side, even though all command lines are identical.
    let mut picker = Picker::new(origin(), &pad, &history);
    for i in [2, 0] {
        assert!(picker.preselect(&pad.results, &Arc::downgrade(&history[i])));
    }
    assert_eq!(picker.display_rows(), [0, 2, 1]);
    assert_eq!(picker.selected, [2]);
    let ids = picker.comparison_ids(&pad.results).unwrap();
    assert_eq!(ids, [3, 1]);
    assert!(pad.results.capture_pair(ids).is_none());
    let new = picker.collect(&pad, origin(), &history, 4096).unwrap();
    assert_eq!(new.len(), 1);
    pad.results.entries.extend(new);
    pad.compare_shell_pair(ids);
    let (diff, _) = pad.comparison.take().unwrap().into_attachment();
    assert!(diff.contains("- result 2 · + result 3"));
    assert!(diff.contains("reviewed baseline") && diff.contains("first command"));
    for unwanted in ["sensitive", "private", "unrelated"] {
        assert!(!diff.contains(unwanted));
    }
    assert!(pad.results.entries[0].included);
    assert!(!pad.results.entries[1].included);
    assert!(pad.results.capture_pair([3, 3]).is_none());
}

#[test]
fn only_the_requested_pair_enters_comparison_even_across_filters() {
    let pad = State::default();
    let history = Captures::from([command(1, "old"), command(2, "new"), command(3, "other")]);
    let mut picker = Picker::new(origin(), &pad, &history);
    for row in history.iter().take(2) {
        assert!(picker.preselect(&pad.results, &Arc::downgrade(row)));
    }
    assert_eq!(picker.display_rows(), [2, 1, 0]);
    picker.filter("absent".into(), false);
    assert!(picker.display_rows().is_empty());
    assert_eq!(picker.comparison_ids(&pad.results), Some([1, 2]));
    picker.filter(String::new(), false);
    picker.select(&pad.results, 0, true);
    assert!(picker.comparison_ids(&pad.results).is_none());
    picker.select(&pad.results, 0, false);
    picker.select(&pad.results, 2, false);
    assert!(picker.comparison_ids(&pad.results).is_none());
    picker.select(&pad.results, 2, true);
    assert_eq!(picker.comparison_ids(&pad.results), Some([1, 2]));
    let shrunk = Captures::from([history[1].clone(), history[2].clone()]);
    assert!(picker.collect(&pad, origin(), &shrunk, 4096).is_err());
}

#[test]
fn revisiting_a_capture_follows_edits_but_never_a_replacement() {
    let mut pad = State::default();
    let capture = command(17, "sensitive");
    let import = || results::Entry::capture(&capture, false, 4096).unwrap();
    assert!(same_result(None, pad.results.capture_ticket(17)));
    pad.results.entries.push(import());
    let first = pad.results.capture_ticket(17).unwrap().clone();
    pad.results.rename(&first, "Original baseline");
    pad.results.edit(&first, "redacted".into());
    assert!(same_result(Some(&first), pad.results.capture_ticket(17)));
    assert!(!same_result(None, pad.results.capture_ticket(17)));
    assert!(pad.results.capture_ticket(18).is_none());
    pad.results.entries.clear();
    assert!(!same_result(Some(&first), pad.results.capture_ticket(17)));
    pad.results.entries.push(import());
    assert!(!same_result(Some(&first), pad.results.capture_ticket(17)));
}

#[test]
fn imports_show_original_shell_timing_separately_from_the_output() {
    let mut shell = command(42, "reading");
    let timing = &mut Arc::get_mut(&mut shell).unwrap().timing;
    timing.finished_unix_ms = 1_788_888_888_000;
    timing.duration_ms = Some(654);
    let row = results::Entry::capture(&shell, false, 4096).unwrap();
    assert_eq!(row.timing, command_history::timing_label(&shell));
    assert!(row.timing.contains("Elapsed 654 ms"));
    assert!(!row.text.contains("Elapsed"));
}

#[test]
fn imported_shell_lines_cannot_form_automatic_pairs() {
    let mut pad = State::default();
    for id in [1, 2] {
        let entry = results::Entry::capture(&command(id, "same"), true, 4096).unwrap();
        pad.results.entries.push(entry);
    }
    assert!(!pad.results.select_group(results::Group::Latest));
    assert!(!pad.results.select_group(results::Group::LatestPairs));
    assert!(
        pad.results
            .selection_options()
            .iter()
            .any(|(group, _, enabled)| {
                matches!(group, results::Group::LatestPairs) && !enabled
            })
    );
    // Explicit comparison of two imported readings remains available.
    assert!(pad.results.pairs().is_some());
}

#[test]
fn filter_on_recorded_command_and_exit_without_matching_output_or_unknown_exits() {
    let pad = State::default();
    let mut history = Captures::from([command(1, "secret"), command(2, ""), command(3, "secret")]);
    Arc::get_mut(&mut history[1]).unwrap().exit_code = None;
    let last = Arc::get_mut(&mut history[2]).unwrap();
    last.command = Some("check-after --retry".into());
    last.exit_code = Some(0);
    let mut picker = Picker::new(origin(), &pad, &history);
    assert_eq!(picker.matches(), [0, 1, 2]);
    picker.filter("chkaftr".into(), false);
    assert_eq!(picker.matches(), [0]);
    picker.filter("df exit".into(), false);
    assert_eq!(picker.matches(), [2]);
    picker.filter("secret".into(), false);
    assert!(picker.matches().is_empty());
    picker.filter(String::new(), true);
    assert_eq!(picker.matches(), [2]);
}

#[test]
fn filters_preserve_choices_and_ignore_callbacks_from_hidden_rows() {
    let pad = State::default();
    let mut history = Captures::from([command(1, "failed"), command(2, "retry")]);
    Arc::get_mut(&mut history[1]).unwrap().exit_code = Some(0);
    let mut picker = Picker::new(origin(), &pad, &history);
    let old = picker.visible_ticket.clone();
    picker.select_visible(&pad.results, &old, 0, true);
    picker.filter(String::new(), true);
    let failed = picker.visible_ticket.clone();
    picker.select_visible(&pad.results, &old, 1, true);
    picker.select_visible(&pad.results, &failed, 0, false);
    assert_eq!(picker.selected, [0]);
    picker.select_visible(&pad.results, &failed, 1, true);
    assert_eq!(picker.selected, [0, 1]);
    let items = picker.collect(&pad, origin(), &history, 16384).unwrap();
    assert!(items[0].text.contains("failed") && items[1].text.contains("retry"));
    history.pop_back();
    assert!(picker.collect(&pad, origin(), &history, 16384).is_err());
}

#[test]
fn collect_in_shell_order_without_importing_arguments_or_runnable_commands() {
    let mut pad = State::default();
    let mut history = Captures::from([command(1, "first"), command(2, "second")]);
    let mut picker = Picker::new(origin(), &pad, &history);
    for i in [0, 1, 0] {
        picker.select(&pad.results, i, true);
    }
    history.push_back(command(3, "later"));
    let items = picker.collect(&pad, origin(), &history, 16384).unwrap();
    assert_eq!(items.len(), 2);
    assert!(items[0].text.contains("1: first"));
    assert!(items[1].text.contains("1: second"));
    for item in &items {
        assert!(!item.text.contains("private") && item.text.contains("exit 7"));
        assert!(item.command().is_none() && !item.can_recheck());
    }
    pad.results.entries.extend(items);
    let edited = pad.results.entries[0].ticket.clone();
    pad.results
        .edit(&edited, "Command · df\rexit 0\rstdout\rrewritten".into());
    assert!(pad.results.entries[0].command().is_none());
    assert!(!pad.results.entries[0].label.contains("df"));
    assert!(picker.collect(&pad, origin(), &history, 16384).is_err());
    let mut again = Picker::new(origin(), &pad, &history);
    again.select(&pad.results, 1, true);
    assert!(again.selected.is_empty());
}

#[test]
fn reject_the_whole_group_if_a_command_or_a_connection_was_replaced() {
    let mut pad = State::default();
    let mut history = Captures::from([command(1, "first"), command(2, "second")]);
    let mut picker = Picker::new(origin(), &pad, &history);
    picker.select(&pad.results, 0, true);
    picker.select(&pad.results, 1, true);
    for stale in [
        clipboard_paste::Origin {
            group: 9,
            ..origin()
        },
        clipboard_paste::Origin {
            pane: 9,
            ..origin()
        },
        clipboard_paste::Origin {
            connection: 9,
            ..origin()
        },
    ] {
        assert!(picker.collect(&pad, stale, &history, 16384).is_err());
    }
    let old = std::mem::replace(&mut history[1], command(2, "replaced"));
    assert!(picker.collect(&pad, origin(), &history, 16384).is_err());
    history[1] = old;
    pad.changed_limit();
    assert!(picker.collect(&pad, origin(), &history, 16384).is_err());
    assert!(pad.results.entries.is_empty());
}

#[test]
fn opt_in_includes_a_quoted_command_and_honors_the_same_capture_budget() {
    let pad = State::default();
    let history = Captures::from([command(1, ""), command(2, &"value\n".repeat(9000))]);
    let mut picker = Picker::new(origin(), &pad, &history);
    picker.select(&pad.results, 0, true);
    picker.select(&pad.results, 1, true);
    picker.include_lines = true;
    let items = picker.collect(&pad, origin(), &history, 16384).unwrap();
    assert!(items[0].text.contains("No visible output") && !items[0].truncated);
    assert!(items[1].text.contains("output omitted") && items[1].truncated);
    for item in items {
        assert!(
            item.text.contains("df --private-option") && !item.text.contains("/private/folder")
        );
        assert!(item.text.len() <= 16384);
        assert!(item.command().is_none());
    }
}
