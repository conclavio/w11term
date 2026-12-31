use super::*;

const SOURCE: Source = (7, 3);

fn draft(task: Task) -> PageState {
    let mut page = PageState::default();
    page.task = Some(task);
    page.evidence = "original capture".into();
    page.question = "Which reading matters?".into();
    if task == Task::Triage {
        page.scratchpad.triage = Some(SOURCE);
    } else {
        page.pane = Some(SOURCE);
    }
    page
}

fn result(page: &mut PageState, stdout: &str) {
    page.scratchpad.finish(Completed {
        source: SOURCE,
        command: "uptime".into(),
        check: ReviewedCheck {
            collected_unix_ms: 1_788_888_888_000,
            elapsed_ms: 125,
            stdout: stdout.into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            partial: false,
            exit_status: Some(0),
        },
    });
}

#[test]
fn initial_checks_only_open_a_blank_review_for_the_original_source() {
    let custom = || Edit::Custom {
        source: SOURCE,
        sequence: 0,
        turns: 0,
    };
    for task in [
        Task::Viewport,
        Task::Explain,
        Task::Scrollback,
        Task::ScrollbackContext,
        Task::CommandOutput,
        Task::LogEntry,
        Task::Triage,
        Task::Scratchpad,
    ] {
        let mut page = draft(task);
        let (source, command) = page.check_draft(custom()).unwrap();
        assert_eq!(source, SOURCE);
        assert!(command.is_empty() && ReviewedCheck::validate(&command).is_err());
        assert!(page.check_draft(Edit::Review("uptime".into())).is_none());
        assert!(page.pending.is_none() && page.attachment.is_none());
        page.sequence += 1;
        assert!(page.check_draft(custom()).is_none());
        page.sequence = 0;
        page.pane = None;
        page.scratchpad.triage = None;
        page.linked = Some(link::Destination::Ssh(SOURCE));
        page.link_commands = true;
        assert!(page.check_draft(custom()).is_none());
    }
    for task in [Task::Draft, Task::LogComparison, Task::CpuProfile] {
        assert!(draft(task).check_draft(custom()).is_none());
    }
}

#[test]
fn inspected_checks_need_two_free_places_and_never_replace_an_open_review() {
    let mut page = draft(Task::Scratchpad);
    assert!(page.new_checks_problem(SOURCE, 2).is_none());
    assert!(page.new_checks_problem(SOURCE, 1).is_none());
    let (ticket, _) = page.begin("Sending", false);
    assert!(page.new_checks_problem(SOURCE, 2).is_some());
    assert!(page.new_checks_problem(SOURCE, 1).is_some());
    page.finish(ticket, Err("Stopped".into()));
    for _ in 0..results::MAX_CHECKS - 2 {
        result(&mut page, "earlier check");
    }
    assert!(page.new_checks_problem(SOURCE, 2).is_none());
    result(&mut page, "one slot left");
    assert!(
        page.new_checks_problem(SOURCE, 2)
            .unwrap()
            .contains("two results")
    );
    assert!(page.attachment.is_none() && page.scratchpad.capacity() == 1);
    assert!(page.new_checks_problem(SOURCE, 1).is_none());
    result(&mut page, "final check");
    assert!(
        page.new_checks_problem(SOURCE, 1)
            .unwrap()
            .contains("a result")
    );
}

#[test]
fn standalone_scratchpad_starts_without_a_capture_and_keeps_unattached_results() {
    let mut page = draft(Task::Scratchpad);
    page.question.clear();
    page.set_evidence(Evidence::Scratchpad(SOURCE).read());
    assert_eq!(page.evidence, "SSH scratchpad");
    assert!(page.is_scratchpad_for(SOURCE));
    assert!(!page.is_scratchpad_for((SOURCE.0, SOURCE.1 + 1)));
    assert!(!page.is_scratchpad_for((SOURCE.0 + 1, SOURCE.1)));
    result(&mut page, "private reading");
    assert!(page.keep_draft());
    page.switch_away();
    assert_eq!(page.recent.len(), 1);
    page.resume(page.sequence);
    assert!(page.is_scratchpad_for(SOURCE));
    assert_eq!(page.draft_text(), "SSH scratchpad");
    assert!(page.attachment.is_none() && page.can_attach_scratchpad());
    page.edit_scratchpad(Edit::Include(page.scratchpad.revision.clone(), false));
    assert!(page.draft_text().contains("private reading"));
}

#[test]
fn missing_provider_is_deferred_only_for_unattached_standalone_checks() {
    let mut page = draft(Task::Scratchpad);
    page.needs_provider = true;
    page.saved_key = true;
    page.prefs.model = "old/model".into();
    page.set_evidence(Evidence::Scratchpad(SOURCE).read());
    assert_eq!(page.assistance_title(), "SSH scratchpad");
    assert!(!page.can_submit() && !page.requires_provider_choice());
    assert!(page.scratchpad_review_problem(SOURCE).is_none());
    result(&mut page, "local result");
    page.edit_scratchpad(Edit::Include(page.scratchpad.revision.clone(), false));
    assert!(page.requires_provider_choice() && page.can_return_to_local_checks());
    assert!(page.scratchpad_review_problem(SOURCE).is_some());
    assert!(!page.can_submit());
    assert_eq!(page.assistance_title(), "Choose provider");
    let sequence = page.sequence;
    page.remove_attachment(sequence);
    assert!(!page.can_return_to_local_checks() && !page.requires_provider_choice());
    assert!(page.needs_provider && !page.can_submit());
    page.edit_scratchpad(Edit::Include(page.scratchpad.revision.clone(), false));
    page.remove_attachment(sequence);
    assert!(page.draft_text().contains("local result") && page.requires_provider_choice());

    let mut report = draft(Task::Triage);
    report.needs_provider = true;
    assert!(report.requires_provider_choice() && !report.can_return_to_local_checks());
    assert!(report.scratchpad_review_problem(SOURCE).is_some());
}

#[test]
fn initial_log_check_is_bound_to_the_live_origin_and_survives_editor_switches() {
    let mut p = draft(Task::LogEntry);
    result(&mut p, "load reading");
    p.pane = None;
    p.linked = Some(link::Destination::Ssh(SOURCE));
    p.link_commands = true;
    assert!(p.check_source().is_none() && !p.can_attach_scratchpad());
    p.pane = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(!p.can_attach_scratchpad());
    p.pane = Some(SOURCE);
    assert!(p.can_attach_scratchpad());
    p.edit_scratchpad(Edit::Include(p.scratchpad.revision.clone(), false));
    assert!(p.draft_text().contains("load reading"));
    p.switch_excerpt(p.sequence);
    assert_eq!(p.draft_text(), "original capture");
    p.switch_excerpt(p.sequence);
    assert!(p.draft_text().contains("load reading"));
    p.remove_attachment(p.sequence);
    assert_eq!(p.draft_text(), "original capture");
    assert_eq!(p.question, "Which reading matters?");
}

#[test]
fn staging_the_first_result_revokes_approval_and_preserves_the_primary_editor() {
    let mut page = draft(Task::CommandOutput);
    page.show_settings = true;
    page.key = Zeroizing::new("unfinished fixture key".into());
    page.command = Some(command::Line::Omitted(Zeroizing::new(
        "private command".into(),
    )));
    result(&mut page, "selected reading");
    result(&mut page, "unselected reading");
    let omitted = page.scratchpad.results.entries[1].ticket.clone();
    page.edit_scratchpad(Edit::Select(omitted, false));
    assert!(page.attachment.is_none() && page.can_attach_scratchpad());
    assert!(!page.can_attach());
    page.review = Some(
        Review::prepare(
            Task::CommandOutput,
            Preferences {
                model: "fixture/model".into(),
                ..Default::default()
            },
            page.evidence.clone(),
        )
        .unwrap(),
    );
    page.edit_scratchpad(Edit::Include(page.scratchpad.revision.clone(), false));
    assert!(page.editing_quote() && page.review.is_none());
    assert!(page.show_settings && !page.key.is_empty());
    assert!(!page.can_attach_scratchpad());
    assert!(!page.change_command(page.sequence, true));
    let copy = page.draft_text().to_owned();
    assert!(copy.contains("selected reading") && !copy.contains("unselected reading"));
    assert!(!copy.contains("private command"));

    page.switch_excerpt(page.sequence);
    assert_eq!(page.draft_text(), "original capture");
    assert!(page.change_command(page.sequence, true));
    page.switch_excerpt(page.sequence);
    assert_eq!(page.draft_text(), copy);
    page.remove_attachment(page.sequence);
    assert!(page.draft_text().contains("private command"));
    assert!(page.change_command(page.sequence, false));
    assert_eq!(page.draft_text(), "original capture");
    assert_eq!(page.question, "Which reading matters?");
    assert!(page.attachment.is_none() && page.can_attach_scratchpad());
}

#[test]
fn initial_triage_checks_never_replace_a_different_attachment_or_cross_connections() {
    let mut page = draft(Task::Triage);
    result(&mut page, "first");
    result(&mut page, "second");
    let revision = page.scratchpad.revision.clone();
    assert_eq!(page.repeat_count(), Some(2));
    page.scratchpad.triage = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(page.repeat_count().is_none());
    page.edit_scratchpad(Edit::Include(revision.clone(), false));
    assert!(page.attachment.is_none());
    page.scratchpad.triage = Some(SOURCE);
    page.redact(redaction::Edit::Toggle);
    page.redact(redaction::Edit::Find("original".into()));
    page.edit_scratchpad(Edit::Include(revision.clone(), false));
    assert!(page.attachment.is_none());
    page.redact(redaction::Edit::Toggle);
    page.edit_scratchpad(Edit::Include(revision, false));
    assert!(page.editing_quote());
    assert_eq!(page.evidence, "original capture");
    assert!(page.draft_text().contains("first") && page.draft_text().contains("second"));
}
