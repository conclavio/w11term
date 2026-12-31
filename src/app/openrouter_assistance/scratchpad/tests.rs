use super::*;
use openrouter::InputLimit;

const SOURCE: Source = (10, 4);

fn turn() -> Turn {
    Turn {
        output: None,
        question: "What should I check?".into(),
        attachment: None,
        formatted: Default::default(),
        reply: Reply {
            text: "~~~bash\nuptime\n~~~".into(),
            model: None,
            truncated: false,
            usage: None,
        },
    }
}

fn page() -> PageState {
    let mut page = PageState::default();
    page.task = Some(Task::Triage);
    page.turns.push(turn());
    page
}

fn capture(page: &mut PageState, source: Source, text: &str) -> Arc<()> {
    capture_command(page, source, "uptime", text)
}

fn capture_command(page: &mut PageState, source: Source, command: &str, text: &str) -> Arc<()> {
    page.scratchpad.triage = Some(source);
    page.scratchpad.finish(Completed {
        source,
        command: command.into(),
        check: ReviewedCheck {
            collected_unix_ms: 1_788_888_888_000,
            elapsed_ms: 125,
            stdout: text.into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            partial: false,
            exit_status: Some(0),
        },
    });
    page.scratchpad
        .results
        .entries
        .last()
        .unwrap()
        .ticket
        .clone()
}

fn include(page: &mut PageState, excerpt: bool) {
    page.edit_scratchpad(Edit::Include(page.scratchpad.revision.clone(), excerpt));
}

fn request_removal(page: &mut PageState, scope: results::Scope) -> Arc<()> {
    page.edit_scratchpad(Edit::ReviewRemoval(page.scratchpad.revision.clone(), scope));
    page.scratchpad.removal().unwrap().ticket.clone()
}

#[test]
fn matching_originals_are_distinct_local_and_preserve_prior_edits() {
    let mut report = performance::tests::report();
    let data = Arc::get_mut(&mut report).unwrap();
    let source = (10, data.target.connection_generation);
    let mut p = page();
    for (index, command) in [
        (0, "uptime"),
        (2, "vmstat 1 5"),
        (4, "pidstat 1 5"),
        (6, "free -m"),
        (9, "top -b -n 1 -w 120"),
    ] {
        data.target.probes[index].command = command.into();
        capture_command(
            &mut p,
            source,
            &data.recheck_command(index).unwrap(),
            "fresh",
        );
    }
    let latest = capture_command(
        &mut p,
        source,
        &data.recheck_command(0).unwrap(),
        "new reading",
    );
    p.report = Arc::downgrade(&report);
    let plan = baselines::Request::plan(&p, &report, source).unwrap();
    let entries = plan.prepare(&p, &report).unwrap();
    assert_eq!(entries.len(), 5);
    assert!(entries.iter().all(|e| !e.included && !e.can_recheck()));
    let hidden = p.scratchpad.results.entries[3].ticket.clone();
    p.edit_scratchpad(Edit::Select(hidden, false));
    assert!(plan.prepare(&p, &report).is_none());
    let first = results::Entry::report_sample(&report, 9).unwrap();
    let old = first.ticket.clone();
    p.keep_originals(source, vec![first]);
    p.scratchpad.results.edit(&old, "masked original".into());
    let revision = baselines::Request::plan(&p, &report, source).unwrap();
    let items = revision.prepare(&p, &report).unwrap();
    assert_eq!(items.len(), 3);
    p.keep_originals(source, items);
    let results = &p.scratchpad.results;
    assert_eq!(results.entries[6].text, "masked original");
    assert!(results.entries[6..].iter().all(|e| !e.included));
    assert!(
        results
            .entries
            .iter()
            .any(|e| Arc::ptr_eq(&latest, &e.ticket) && e.included)
    );
    assert!(p.attachment.is_none() && p.pending.is_none() && p.review.is_none());
    assert!(revision.prepare(&p, &report).is_none());
    assert!(baselines::Request::plan(&p, &report, source).is_none());
}

#[test]
fn matching_originals_require_live_intact_checks_and_room_for_the_whole_batch() {
    let mut report = performance::tests::report();
    let data = Arc::get_mut(&mut report).unwrap();
    let source = (10, data.target.connection_generation);
    let mut p = page();
    for (index, command) in [(0, "uptime"), (2, "vmstat 1 5"), (6, "free -m")] {
        data.target.probes[index].command = command.into();
        capture_command(
            &mut p,
            source,
            &data.recheck_command(index).unwrap(),
            "fresh",
        );
    }
    data.collection.samples[6].stdout.text.clear();
    data.collection.samples[6].stderr.text.clear();
    assert!(baselines::Request::plan(&p, &report, source).is_none());
    p.report = Arc::downgrade(&report);
    assert!(baselines::Request::plan(&p, &report, (10, source.1 + 1)).is_none());
    let plan = baselines::Request::plan(&p, &report, source).unwrap();
    assert_eq!(plan.prepare(&p, &report).unwrap().len(), 2);
    assert!(plan.prepare(&p, &performance::tests::report()).is_none());
    p.sequence += 1;
    assert!(plan.prepare(&p, &report).is_none());
    for _ in 3..results::MAX_CHECKS - 1 {
        capture(&mut p, source, "similar plain command");
    }
    let full = baselines::Request::plan(&p, &report, source).unwrap();
    assert!(full.prepare(&p, &report).is_none());
    let first = p.scratchpad.results.entries[0].ticket.clone();
    p.scratchpad
        .results
        .edit(&first, "Command · uptime\rchanged".into());
    let plan = baselines::Request::plan(&p, &report, source).unwrap();
    let one = plan.prepare(&p, &report).unwrap();
    assert_eq!(one.len(), 1);
    assert!(one[0].heading().contains("vmstat"));
}

#[test]
fn report_pairs_are_original_first_even_if_imported_late_and_match_only_intact_probes() {
    let mut report = performance::tests::report();
    let data = Arc::get_mut(&mut report).unwrap();
    let mut p = page();
    for (index, command) in [
        (0, "uptime"),
        (2, "vmstat 1 5"),
        (4, "pidstat 1 5"),
        (6, "free -m"),
    ] {
        data.target.probes[index].command = command.into();
        capture_command(
            &mut p,
            SOURCE,
            &data.recheck_command(index).unwrap(),
            "fresh",
        );
    }
    for index in [6, 4, 2, 0] {
        p.scratchpad
            .results
            .entries
            .push(results::Entry::report_sample(&report, index).unwrap());
    }
    let command = report.recheck_command(0).unwrap();
    let latest = capture_command(&mut p, SOURCE, &command, "newest");
    capture_command(&mut p, SOURCE, "vmstat 1 5", "similar command");
    let items = &mut p.scratchpad.results;
    let choose = |items: &mut results::Results| {
        assert!(items.select_group(results::Group::ReportPairs));
        items
            .pairs()
            .unwrap()
            .into_iter()
            .map(|pair| pair.map(|(i, _)| i))
            .collect::<Vec<_>>()
    };
    assert!(
        items
            .selection_options()
            .iter()
            .any(|(_, label, enabled)| *enabled && *label == "Select latest 3 report pairs")
    );
    assert_eq!(choose(items), [[5, 2], [4, 3], [7, 8]]);
    assert!(items.edit(&latest, "Command · uptime\rmodified header".into()));
    assert_eq!(choose(items), [[6, 1], [5, 2], [4, 3]]);
    let baseline = items.entries[5].ticket.clone();
    assert!(items.edit(&baseline, String::new()));
    assert_eq!(choose(items), [[7, 0], [6, 1], [4, 3]]);
    assert!(items.select_group(results::Group::Latest));
    assert!(!items.entries[4..8].iter().any(|e| e.included));
}

#[test]
fn original_sample_is_unchecked_non_executable_and_excludes_other_report_fields() {
    let mut report = performance::tests::report();
    let data = Arc::get_mut(&mut report).unwrap();
    data.target.probes[9].command = "top -b -n 1 -w 120".into();
    data.collection.samples[9].stdout.text = "Command · untrusted line\r\nmeasured row".into();
    let mut p = page();
    let source = (10, report.target.connection_generation);
    assert!(p.baseline_revision(&report, source, 9).is_none());
    p.scratchpad.triage = Some(source);
    assert!(p.baseline_revision(&report, source, 9).is_some());
    assert!(p.baseline_revision(&report, source, 8).is_none());
    assert!(
        p.baseline_revision(&report, (10, source.1 + 1), 9)
            .is_none()
    );
    let first = results::Entry::report_sample(&report, 9).unwrap();
    let text = first.full_text();
    assert!(text.contains("stdout · truncated\nCommand · untrusted line\nmeasured row"));
    assert!(text.contains("stderr\nfirst\nsecond"));
    assert!(first.truncated && !first.included && !first.can_recheck());
    assert!(first.command().is_none() && first.check_key().is_none());
    for excluded in ["private", "unrelated", "top -b", "truncated\n\n"] {
        assert!(!text.contains(excluded));
    }
    let ticket = first.ticket.clone();
    p.scratchpad.results.entries.push(first);
    assert!(p.baseline_revision(&report, source, 9).is_none());
    let command = report.recheck_command(9).unwrap();
    capture_command(&mut p, source, &command, "new reading");
    assert!(p.scratchpad.results.pairs().is_none());
    p.scratchpad.results.edit(&ticket, "masked baseline".into());
    p.scratchpad.results.include(&ticket, true);
    let pairs = p.scratchpad.results.pairs().unwrap();
    assert!(pairs[0][0].1.command().is_none());
    let diff = comparison::Preview::build(pairs).into_attachment().0;
    assert!(diff.contains("masked baseline") && diff.contains("new reading"));
    assert!(diff.contains("Capture truncated") && !diff.contains("untrusted line"));
}

#[test]
fn cleanup_requires_the_current_confirmation_and_exact_selection() {
    let mut page = page();
    let a = capture(&mut page, SOURCE, "a");
    let b = capture(&mut page, SOURCE, "b");
    let cancelled = request_removal(&mut page, results::Scope::All);
    page.edit_scratchpad(Edit::FinishRemoval(cancelled.clone(), false));
    let old = request_removal(&mut page, results::Scope::Selected);
    page.edit_scratchpad(Edit::FinishRemoval(cancelled, true));
    assert_eq!(page.scratchpad.removal().unwrap().count, 2);
    page.edit_scratchpad(Edit::Select(a.clone(), false));
    page.edit_scratchpad(Edit::FinishRemoval(old, true));
    let old = request_removal(&mut page, results::Scope::Selected);
    page.edit_scratchpad(Edit::Select(a, true));
    page.edit_scratchpad(Edit::Select(b.clone(), false));
    page.edit_scratchpad(Edit::FinishRemoval(old, true));
    let old = request_removal(&mut page, results::Scope::Unselected);
    page.edit_scratchpad(Edit::Expand(b.clone()));
    type_text(&mut page, &b, "");
    page.edit_scratchpad(Edit::FinishRemoval(old, true));
    assert_eq!(page.scratchpad.results.entries.len(), 2);
    let remove = request_removal(&mut page, results::Scope::Unselected);
    page.edit_scratchpad(Edit::FinishRemoval(remove, true));
    assert_eq!(page.scratchpad.results.entries.len(), 1);
    assert!(page.scratchpad.editing.is_none());
    assert_eq!(page.scratchpad.origin, Some(SOURCE));
    let clear = request_removal(&mut page, results::Scope::All);
    page.edit_scratchpad(Edit::FinishRemoval(clear, true));
    assert_eq!(page.scratchpad.origin, None);
    assert!(page.scratchpad.results.entries.is_empty());
    assert_eq!(page.scratchpad.capacity(), ReviewedCheck::MAX_GROUP);
}

#[test]
fn keeping_the_latest_pair_frees_space_for_a_full_group() {
    let mut page = page();
    for n in 1..=results::MAX_CHECKS {
        capture(&mut page, SOURCE, &format!("sample-{n}"));
    }
    assert_eq!(page.scratchpad.capacity(), 0);
    page.edit_scratchpad(Edit::SelectGroup(
        page.scratchpad.revision.clone(),
        results::Group::LatestPairs,
    ));
    let remove = request_removal(&mut page, results::Scope::Unselected);
    assert_eq!(
        page.scratchpad.removal().unwrap().count,
        results::MAX_CHECKS - 2
    );
    page.edit_scratchpad(Edit::FinishRemoval(remove, true));
    let entries = &page.scratchpad.results.entries;
    assert_eq!(entries.len(), 2);
    assert!(entries[0].text.contains("sample-11"));
    assert!(entries[1].text.contains("sample-12"));
    assert_eq!(page.scratchpad.capacity(), ReviewedCheck::MAX_GROUP);
    assert_eq!(page.repeat_count(), Some(2));
}

#[test]
fn removing_earlier_readings_preserves_the_editor_and_masked_attachment() {
    let mut page = page();
    page.question = "What changed?".into();
    capture(&mut page, SOURCE, "first");
    let kept = capture(&mut page, SOURCE, "second");
    capture(&mut page, SOURCE, "third");
    include(&mut page, false);
    page.attachment = Some(Attachment::Scratchpad {
        scratchpad: "[masked]".into(),
    });
    page.edit_scratchpad(Edit::Select(kept.clone(), false));
    page.edit_scratchpad(Edit::Expand(kept.clone()));
    page.edit_scratchpad(Edit::LocalName(
        kept.clone(),
        page.scratchpad.editor_number,
        "Retry".into(),
    ));
    let remove = request_removal(&mut page, results::Scope::Selected);
    assert_eq!(page.scratchpad.removal().unwrap().count, 2);
    page.edit_scratchpad(Edit::FinishRemoval(remove, true));
    let (index, row) = page.scratchpad.open_result().unwrap();
    assert_eq!(index, 0);
    assert!(Arc::ptr_eq(&kept, &row.ticket));
    assert_eq!(row.local_name, "Retry");
    assert!(!row.included && !row.can_append());
    assert_eq!(page.draft_text(), "[masked]");
    assert_eq!(page.question, "What changed?");
}

#[test]
fn changing_timestamp_mode_retires_old_approvals_and_stages_exactly_the_displayed_diff() {
    let mut page = page();
    capture(
        &mut page,
        SOURCE,
        "[2026-11-01T01:42:00-07:00] ready\n[2026-11-01T01:43:00-07:00] load 3\n",
    );
    capture(
        &mut page,
        SOURCE,
        "2026-11-01T10:42:00Z ready\n2026-11-01T10:43:00Z load 7\n",
    );
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    let exact = page.scratchpad.revision.clone();
    let preview = |page: &PageState| {
        page.scratchpad
            .comparison
            .as_ref()
            .unwrap()
            .export_text()
            .unwrap()
            .to_string()
    };
    let original = preview(&page);
    assert!(original.contains("ready"));
    page.edit_scratchpad(Edit::IgnoreTimestamps(exact.clone(), true));
    page.edit_scratchpad(Edit::AttachChanges(exact));
    assert!(page.attachment.is_none());
    let messages = preview(&page);
    assert!(messages.contains("Leading timestamps ignored for comparison."));
    assert!(!messages.contains("ready"));
    assert!(messages.contains("[2026-11-01T01:43:00-07:00] load 3"));
    assert!(messages.contains("2026-11-01T10:43:00Z load 7"));
    page.edit_scratchpad(Edit::IgnoreTimestamps(
        page.scratchpad.revision.clone(),
        false,
    ));
    assert_eq!(preview(&page), original);
    page.edit_scratchpad(Edit::IgnoreTimestamps(
        page.scratchpad.revision.clone(),
        true,
    ));
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    assert_eq!(page.draft_text(), messages.replace('\n', "\r"));
}

#[test]
fn cleanup_retires_comparisons_and_refreshes_search_positions() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "hit A");
    let last = capture(&mut page, SOURCE, "hit B");
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    assert!(page.scratchpad.comparison.is_some());
    let compare = page.scratchpad.revision.clone();
    let remove = request_removal(&mut page, results::Scope::Selected);
    page.edit_scratchpad(Edit::FinishRemoval(remove, true));
    page.edit_scratchpad(Edit::AttachChanges(compare));
    assert!(page.scratchpad.comparison.is_none() && page.attachment.is_none());
    let new = capture(&mut page, SOURCE, "hit C");
    capture(&mut page, SOURCE, "hit D");
    page.edit_scratchpad(Edit::Remove(first));
    page.edit_scratchpad(Edit::Remove(last));
    page.edit_scratchpad(Edit::Select(new, false));
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let ticket = page.scratchpad.finder.as_ref().unwrap().ticket.clone();
    page.edit_scratchpad(Edit::Query(ticket, "hit".into()));
    let stale = attach_match(&page);
    let remove = request_removal(&mut page, results::Scope::Unselected);
    page.edit_scratchpad(Edit::FinishRemoval(remove, true));
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains("Scratchpad result 1"));
    assert!(page.draft_text().contains("hit D") && !page.draft_text().contains("hit C"));
}

#[test]
fn local_names_follow_the_result_without_changing_evidence_or_repeat_identity() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "before");
    let second = capture(&mut page, SOURCE, "after");
    page.edit_scratchpad(Edit::Expand(second.clone()));
    let editor = page.scratchpad.editor_number;
    let revision = page.scratchpad.revision.clone();
    let rename = |name: &str| Edit::LocalName(second.clone(), editor, name.into());
    page.edit_scratchpad(rename("After restart"));
    assert!(Arc::ptr_eq(&page.scratchpad.revision, &revision));
    page.edit_scratchpad(Edit::Remove(first));
    let entry = &page.scratchpad.results.entries[0];
    assert_eq!(entry.heading(), "After restart · exit 0");
    assert_eq!(entry.command().as_deref(), Some("uptime"));
    assert_eq!(entry.activity_status(), "exit 0");
    assert!(!entry.full_text().contains("restart"));
    let edited = entry.text.replace("after", "masked");
    type_text(&mut page, &second, &edited);
    include(&mut page, false);
    assert!(page.draft_text().contains("masked") && !page.draft_text().contains("restart"));
    page.edit_scratchpad(Edit::Expand(second.clone()));
    page.edit_scratchpad(Edit::Expand(second.clone()));
    page.edit_scratchpad(rename("stale editor"));
    assert_eq!(
        page.scratchpad.results.entries[0].heading(),
        "After restart · exit 0"
    );
    let current = page.scratchpad.editor_number;
    page.edit_scratchpad(Edit::LocalName(
        second.clone(),
        current,
        "\r\n雪".repeat(70),
    ));
    assert_eq!(
        page.scratchpad.results.entries[0].local_name,
        "雪".repeat(64)
    );
    page.edit_scratchpad(Edit::LocalName(second, current, "  ".into()));
    assert_eq!(
        page.scratchpad.results.entries[0].heading(),
        "uptime · exit 0"
    );
}

fn type_text(page: &mut PageState, entry: &Arc<()>, text: &str) {
    page.edit_scratchpad(Edit::Text(
        entry.clone(),
        page.scratchpad.editor_number,
        text.into(),
    ));
}

fn find_in(page: &mut PageState, ticket: &Arc<()>, phrase: &str) {
    page.edit_scratchpad(Edit::Expand(ticket.clone()));
    page.edit_scratchpad(Edit::Find(ticket.clone(), page.scratchpad.editor_number));
    let panel = page.scratchpad.finder.as_ref().unwrap();
    page.edit_scratchpad(Edit::Query(panel.ticket.clone(), phrase.into()));
}

fn attach_match(page: &PageState) -> Edit {
    use sha2::{Digest, Sha256};
    let pad = &page.scratchpad;
    Edit::AttachMatch(
        pad.finder.as_ref().unwrap().revision.clone(),
        pad.revision.clone(),
        match &page.attachment {
            Some(Attachment::Scratchpad { scratchpad }) => {
                Some(Sha256::digest(scratchpad.as_bytes()).into())
            }
            _ => None,
        },
    )
}

#[test]
fn scratchpad_shortcuts_stay_in_the_open_finder_even_before_a_reply() {
    use crate::input::{AnalysisFinder, AnalysisKey};
    let mut page = page();
    page.loaded = true;
    page.evidence = "baseline".into();
    let first = capture(&mut page, SOURCE, "hit first");
    capture(&mut page, SOURCE, "hit second");
    let conversation = page.search_target(4).unwrap();
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let all = page.search_target(4).unwrap();
    assert!(matches!(all.finder, Some(AnalysisFinder::Scratchpad(_))));
    page.search_key(conversation, AnalysisKey::Find);
    assert!(page.find.is_none());
    page.search_key(all, AnalysisKey::Close);
    assert_eq!(page.search_target(4), Some(conversation));
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let current = page.search_target(4).unwrap();
    assert_ne!(all, current);
    let ticket = page.scratchpad.finder.as_ref().unwrap().ticket.clone();
    page.edit_scratchpad(Edit::Query(ticket, "hit".into()));
    page.search_key(current, AnalysisKey::Previous);
    page.search_key(all, AnalysisKey::Next);
    page.search_key(all, AnalysisKey::Close);
    assert!(page.attachment.is_none());
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains("hit second"));
    page.detach();
    page.scratchpad.dismiss();
    page.turns.clear();
    assert!(page.search_target(4).is_none());
    find_in(&mut page, &first, "hit");
    let local = page.search_target(4).unwrap();
    assert!(matches!(local.finder, Some(AnalysisFinder::Scratchpad(_))));
    page.search_key(local, AnalysisKey::Close);
    assert!(page.search_target(4).is_none() && page.attachment.is_none());
}

#[test]
fn search_all_preserves_local_edits_and_only_stages_the_current_match() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "error first\n1\n2\n3\n4\n5\nerror next");
    let middle = capture(&mut page, SOURCE, "unrelated");
    let last = capture(&mut page, SOURCE, "ERROR private");
    page.edit_scratchpad(Edit::Expand(last.clone()));
    let stale_open = Edit::FindAll(page.scratchpad.revision.clone());
    page.edit_scratchpad(Edit::Select(last.clone(), false));
    page.edit_scratchpad(stale_open);
    assert!(page.scratchpad.finder.is_none());
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let ticket = page.scratchpad.finder.as_ref().unwrap().ticket.clone();
    let step = |page: &mut PageState, back| {
        let revision = page.scratchpad.finder.as_ref().unwrap().revision.clone();
        page.edit_scratchpad(Edit::Step(revision, back));
    };
    page.edit_scratchpad(Edit::Query(ticket.clone(), "eRrOr".into()));
    step(&mut page, true);
    let stale = attach_match(&page);
    type_text(&mut page, &last, "ERROR revised");
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    step(&mut page, false);
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains("error next") && !page.draft_text().contains("error first"));
    step(&mut page, false);
    let stale = attach_match(&page);
    page.edit_scratchpad(Edit::Remove(middle));
    page.edit_scratchpad(stale);
    assert!(!page.draft_text().contains("revised"));
    step(&mut page, true);
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains("Scratchpad result 2"));
    assert!(page.draft_text().contains("ERROR revised") && !page.draft_text().contains("private"));
    assert!(!page.scratchpad.results.entries[1].included);
    page.edit_scratchpad(Edit::Query(ticket, "missing".into()));
    let before = page.draft_text().to_string();
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text(), before);
    page.edit_scratchpad(Edit::Remove(first));
    let clear = request_removal(&mut page, results::Scope::All);
    page.edit_scratchpad(Edit::FinishRemoval(clear, true));
    assert!(page.scratchpad.finder.is_none());
}

#[test]
fn append_an_edited_result_without_rebuilding_the_masked_copy_or_reusing_approval() {
    let mut page = page();
    page.question = "Compare readings".into();
    let disk = capture(&mut page, SOURCE, "disk-private");
    include(&mut page, false);
    let cpu = capture(&mut page, SOURCE, "cpu-private");
    capture(&mut page, SOURCE, "unrelated");
    page.edit_scratchpad(Edit::Expand(cpu.clone()));
    let add = |p: &PageState| {
        Edit::AppendResult(
            p.scratchpad.revision.clone(),
            p.scratchpad.editor_number,
            p.result_addition().unwrap().1,
        )
    };
    let stale = add(&page);
    type_text(&mut page, &cpu, "edited cpu");
    page.edit_scratchpad(stale);
    let older = add(&page);
    *page.attachment.as_mut().unwrap().text_mut() = "disk\r\n[masked]".into();
    page.edit_scratchpad(older);
    assert_eq!(page.draft_text(), "disk\r\n[masked]");
    page.review = Some(
        Review::prepare(
            Task::Draft,
            Preferences {
                model: "fixture/test".into(),
                ..Default::default()
            },
            "earlier review".into(),
        )
        .unwrap(),
    );
    page.edit_scratchpad(add(&page));
    assert_eq!(page.draft_text(), "disk\r[masked]\r\redited cpu");
    assert!(page.review.is_none() && page.pending.is_none());
    assert_eq!(page.question, "Compare readings");
    assert!(page.result_addition().is_err());
    page.edit_scratchpad(Edit::Select(disk.clone(), false));
    page.edit_scratchpad(Edit::Select(disk.clone(), true));
    page.edit_scratchpad(Edit::Expand(disk));
    assert!(page.result_addition().is_err());
    page.scratchpad.finish_attachment(true);
    assert_eq!(
        page.scratchpad
            .results
            .entries
            .iter()
            .map(|e| e.included)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
}

#[test]
fn batch_append_keeps_masked_text_handles_stale_clicks_and_only_stages_new_checks() {
    let mut p = page();
    p.question = "Compare readings".into();
    let old = capture(&mut p, SOURCE, "never reconstruct");
    include(&mut p, false);
    let first = capture(&mut p, SOURCE, "first secret");
    let skipped = capture(&mut p, SOURCE, "unchecked");
    let last = capture(&mut p, SOURCE, "last secret");
    let append = |p: &PageState| {
        Edit::AppendSelected(
            p.scratchpad.revision.clone(),
            p.selected_addition().unwrap().target,
        )
    };
    let stale = append(&p);
    p.edit_scratchpad(Edit::Select(skipped, false));
    p.edit_scratchpad(stale);
    assert!(!p.draft_text().contains("unchecked"));
    let stale = append(&p);
    p.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut p, &first, "CPU\r\n[masked]");
    p.edit_scratchpad(stale);
    assert!(!p.draft_text().contains("CPU"));
    p.edit_scratchpad(Edit::Expand(last.clone()));
    type_text(&mut p, &last, "RAM");
    p.edit_scratchpad(Edit::Select(old.clone(), false));
    p.edit_scratchpad(Edit::Select(old, true));
    let stale = append(&p);
    *p.attachment.as_mut().unwrap().text_mut() = "edited\r\ndraft".into();
    p.edit_scratchpad(stale);
    assert_eq!(p.draft_text(), "edited\r\ndraft");
    assert_eq!(p.selected_addition().unwrap().indices, [1, 3]);
    p.edit_scratchpad(append(&p));
    assert_eq!(p.draft_text(), "edited\rdraft\r\rCPU\r[masked]\r\rRAM");
    assert_eq!(p.question, "Compare readings");
    assert!(p.pending.is_none() && p.selected_addition().is_err());
    p.scratchpad.finish_attachment(true);
    assert_eq!(
        p.scratchpad
            .results
            .entries
            .iter()
            .map(|e| e.included)
            .collect::<Vec<_>>(),
        [true, false, false, false]
    );
}

#[test]
fn batch_append_is_all_or_nothing_including_separators_and_multibyte_text() {
    let mut p = page();
    p.input_limit = InputLimit::CHOICES[0];
    capture(&mut p, SOURCE, "old");
    include(&mut p, false);
    *p.attachment.as_mut().unwrap().text_mut() = "a".into();
    let first = capture(&mut p, SOURCE, "first");
    p.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut p, &first, "雪");
    let last = capture(&mut p, SOURCE, "last");
    p.edit_scratchpad(Edit::Expand(last.clone()));
    type_text(&mut p, &last, "  ");
    assert!(p.selected_addition().is_err());
    let n = p.input_limit.bytes() - "a\r\r雪\r\r".len();
    type_text(&mut p, &last, &"b".repeat(n + 1));
    assert!(p.selected_addition().is_err());
    assert_eq!(p.draft_text(), "a");
    type_text(&mut p, &last, &"b".repeat(n));
    let target = p.selected_addition().unwrap().target;
    p.edit_scratchpad(Edit::AppendSelected(p.scratchpad.revision.clone(), target));
    assert_eq!(p.draft_text().len(), p.input_limit.bytes());
    assert!(p.draft_text().starts_with("a\r\r雪\r\rb"));
}

#[test]
fn full_results_cannot_expand_an_attached_match_or_overflow_the_selected_budget() {
    let mut p = page();
    let first = capture(&mut p, SOURCE, "needle\nprivate");
    find_in(&mut p, &first, "needle");
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(revision, Some(1)));
    p.edit_scratchpad(attach_match(&p));
    assert!(!p.draft_text().contains("private"));
    if p.scratchpad.editing.is_none() {
        p.edit_scratchpad(Edit::Expand(first));
    }
    assert!(p.result_addition().is_err());
    assert!(p.selected_addition().is_err());
    let next = capture(&mut p, SOURCE, "new");
    p.edit_scratchpad(Edit::Expand(next.clone()));
    p.input_limit = InputLimit::CHOICES[0];
    let existing = context::input_bytes(p.draft_text());
    let remaining = p.input_limit.bytes() - existing - 2;
    type_text(&mut p, &next, &"z".repeat(remaining));
    assert!(p.result_addition().is_ok());
    type_text(&mut p, &next, &"z".repeat(remaining + 1));
    assert!(p.result_addition().is_err());
    p.detach();
    assert!(p.result_addition().is_err());
}

#[test]
fn all_matching_lines_stay_scoped_to_the_current_edited_result_and_reject_stale_actions() {
    let mut p = page();
    let first = capture(&mut p, SOURCE, "hidden\nneedle private");
    let second = capture(&mut p, SOURCE, "needle unrelated");
    p.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut p, &first, "needle A\nhidden\nNEEDLE B");
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(ticket, "needle".into()));
    let stale = attach_match(&p);
    let version = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(version, Some(2)));
    p.edit_scratchpad(stale);
    assert!(p.attachment.is_none());
    let current = |p: &PageState| p.scratchpad.finder.as_ref().unwrap().revision.clone();
    let stale = attach_match(&p);
    p.edit_scratchpad(Edit::Step(current(&p), true));
    p.edit_scratchpad(stale);
    assert!(p.attachment.is_none());
    p.edit_scratchpad(Edit::Step(current(&p), false));
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(
        p.draft_text().replace('\r', "\n"),
        "Scratchpad result 1 · Matching lines\n1: needle A\n3: NEEDLE B"
    );
    assert!(!p.scratchpad.results.entries[0].can_append());
    assert!(Arc::ptr_eq(
        &p.scratchpad.results.entries[1].ticket,
        &second
    ));
    assert!(p.scratchpad.results.entries[1].can_append());
}

#[test]
fn saving_search_uses_current_checked_matches_without_staging_or_revealing_other_lines() {
    let mut p = page();
    let excluded = capture(&mut p, SOURCE, "hit unchecked");
    let included = capture(&mut p, SOURCE, "private\nhit checked\nother");
    p.edit_scratchpad(Edit::Select(excluded, false));
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    let target = |p: &PageState| {
        finder::SaveTarget::new(p.scratchpad.finder.as_ref().unwrap(), p.input_limit.bytes())
    };
    let version = p.scratchpad.revision.clone();
    assert!(target(&p).snapshot(&p, &version).is_none());
    p.edit_scratchpad(Edit::Query(ticket.clone(), "hit".into()));
    let old = target(&p);
    let mode = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(mode, Some(search::Excerpt::ALL.len())));
    assert!(old.snapshot(&p, &version).is_none());
    let current = target(&p);
    let Some(save::Snapshot::Excerpt(text)) = current.snapshot(&p, &version) else {
        panic!("expected checked matches")
    };
    assert!(text.starts_with("Scratchpad result 2 · Matching lines\n"));
    assert!(text.ends_with(": hit checked"));
    assert!(!text.contains("private") && !text.contains("unchecked"));
    assert!(p.attachment.is_none());
    p.attachment = Some(Attachment::Scratchpad {
        scratchpad: "earlier edit".into(),
    });
    assert!(current.snapshot(&p, &version).is_none());
    p.attachment = None;
    p.edit_scratchpad(Edit::Select(included, false));
    assert!(current.snapshot(&p, &version).is_none());
    assert!(target(&p).snapshot(&p, &p.scratchpad.revision).is_none());
    p.edit_scratchpad(Edit::CloseFind(ticket));
    assert!(current.snapshot(&p, &p.scratchpad.revision).is_none());
}

#[test]
fn checked_matches_follow_result_edits_selection_and_staged_line_coverage() {
    let mut p = page();
    p.question = "Explain the change".into();
    let excluded = capture(&mut p, SOURCE, "hit unchecked");
    let changed = capture(&mut p, SOURCE, "hit original");
    capture(&mut p, SOURCE, "no relevant lines");
    let last = capture(&mut p, SOURCE, "prefix\nhit sample\nsuffix");
    p.edit_scratchpad(Edit::Select(excluded, false));
    p.edit_scratchpad(Edit::Expand(changed.clone()));
    type_text(
        &mut p,
        &changed,
        "extra\nHIT edited hit\r\nprivate\nhit next\nlater details",
    );
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(ticket.clone(), "hit".into()));
    let mode = |p: &mut PageState, index| {
        let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
        p.edit_scratchpad(Edit::ExcerptMode(revision, Some(index)));
    };
    mode(&mut p, 2);
    let narrow = attach_match(&p);
    mode(&mut p, 3);
    p.edit_scratchpad(narrow);
    let wide = attach_match(&p);
    mode(&mut p, 2);
    p.edit_scratchpad(wide);
    assert!(p.attachment.is_none());
    mode(&mut p, 3);
    let stale = attach_match(&p);
    p.edit_scratchpad(Edit::Select(last.clone(), false));
    p.edit_scratchpad(stale);
    assert!(p.attachment.is_none());
    p.edit_scratchpad(Edit::Select(last, true));
    p.edit_scratchpad(attach_match(&p));
    let text = p.draft_text().replace('\r', "\n");
    assert!(text.starts_with("Scratchpad result 2 · Matching lines\n2: HIT edited hit\n4: hit next\n\nScratchpad result 4 · Matching lines\n"));
    assert!(text.ends_with(": hit sample"));
    assert!(!text.contains("private") && !text.contains("original"));
    assert_eq!(p.question, "Explain the change");
    *p.attachment.as_mut().unwrap().text_mut() = "[masked]".into();
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), "[masked]");
    p.edit_scratchpad(Edit::Query(ticket.clone(), "later".into()));
    let stale = attach_match(&p);
    *p.attachment.as_mut().unwrap().text_mut() = "[edited]".into();
    p.edit_scratchpad(stale);
    assert_eq!(p.draft_text(), "[edited]");
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(
        p.draft_text().replace('\r', "\n"),
        "[edited]\n\nScratchpad result 2 · Matching lines\n5: later details"
    );
    type_text(&mut p, &changed, "hit original");
    p.edit_scratchpad(Edit::Query(ticket, "hit".into()));
    p.edit_scratchpad(attach_match(&p));
    assert!(!p.draft_text().contains("hit"));
    p.scratchpad.finish_attachment(true);
    let selected: Vec<_> = p
        .scratchpad
        .results
        .entries
        .iter()
        .map(|e| e.included)
        .collect();
    assert_eq!(selected, [false, false, true, false]);
}

#[test]
fn a_checked_excerpt_uses_spare_space_and_retires_the_old_limit() {
    let mut p = page();
    p.input_limit = InputLimit::CHOICES[0];
    capture(&mut p, SOURCE, &format!("hit {}\n", "x".repeat(11_000)));
    capture(&mut p, SOURCE, "hit tiny");
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(ticket, "hit".into()));
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(revision, Some(3)));
    let stale = attach_match(&p);
    p.change_input_limit(InputLimit::default());
    p.edit_scratchpad(stale);
    assert!(p.attachment.is_none());
    p.change_input_limit(InputLimit::CHOICES[0]);
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().contains(&"x".repeat(11_000)));
    assert!(p.draft_text().ends_with("hit tiny"));
    assert!(!p.draft_text().contains("omitted"));
}

#[test]
fn checked_tail_switch_retires_the_previous_action_and_uses_each_reading() {
    let mut p = page();
    p.input_limit = InputLimit::CHOICES[0];
    for name in ["alpha", "beta"] {
        capture(
            &mut p,
            SOURCE,
            &format!(
                "error {name} first\n{}error {name} last",
                "error middle\n".repeat(900)
            ),
        );
    }
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(ticket, "error".into()));
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(revision, Some(3)));
    let stale = attach_match(&p);
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::LastLines(revision, true));
    p.edit_scratchpad(stale);
    assert!(p.attachment.is_none());
    p.edit_scratchpad(attach_match(&p));
    let last = p.draft_text();
    assert_eq!(last.matches("[Earlier matching lines omitted]").count(), 2);
    assert!(last.contains("error alpha last") && last.contains("error beta last"));
    assert!(!last.contains(" first"));
    *p.attachment.as_mut().unwrap().text_mut() = "masked".into();
    p.change_input_limit(InputLimit::default());
    p.edit_scratchpad(attach_match(&p));
    assert!(!p.draft_text().contains(" last"));
    assert!(p.draft_text().contains("error alpha first"));
    assert!(p.draft_text().contains("error beta first"));
}

#[test]
fn checked_matching_lines_share_space_and_append_only_uncovered_rows() {
    let mut p = page();
    p.input_limit = InputLimit::CHOICES[0];
    for name in ["before", "after"] {
        let output = (1..=1200)
            .map(|n| format!("hit {name} {n} 雪\n"))
            .collect::<String>();
        capture(&mut p, SOURCE, &output);
    }
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let ticket = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(ticket, "hit".into()));
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(revision, Some(3)));
    p.edit_scratchpad(attach_match(&p));
    let first = p.draft_text().to_owned();
    assert!((16_000..=16_384).contains(&first.len()));
    assert_eq!(first.matches("[More matching lines omitted]").count(), 2);
    assert!(first.contains("hit before 1 雪") && first.contains("hit after 1 雪"));
    *p.attachment.as_mut().unwrap().text_mut() = "masked\r\nfirst batch".into();
    p.change_input_limit(InputLimit::default());
    p.edit_scratchpad(attach_match(&p));
    let next = p.draft_text();
    assert!(next.starts_with("masked\rfirst batch\r\r"));
    assert!(!next.contains("hit before 1 雪") && !next.contains("hit after 1 雪"));
    assert!(!next.contains("[More matching lines omitted]"));
    assert_eq!(
        first.matches("hit ").count() + next.matches("hit ").count(),
        2400
    );
}

#[test]
fn checked_matches_are_atomic_with_a_small_budget_or_an_oversized_line() {
    let mut p = page();
    p.input_limit = InputLimit::CHOICES[0];
    for _ in 0..3 {
        capture(&mut p, SOURCE, &format!("hit {}", "雪".repeat(2100)));
    }
    let huge = capture(&mut p, SOURCE, &format!("hit {}", "x".repeat(9000)));
    p.edit_scratchpad(Edit::FindAll(p.scratchpad.revision.clone()));
    let panel = p.scratchpad.finder.as_ref().unwrap();
    p.edit_scratchpad(Edit::Query(panel.ticket.clone(), "hit".into()));
    let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
    p.edit_scratchpad(Edit::ExcerptMode(revision, Some(3)));
    p.edit_scratchpad(attach_match(&p));
    assert!(p.attachment.is_none());
    p.edit_scratchpad(Edit::Select(huge, false));
    p.edit_scratchpad(attach_match(&p));
    assert!(p.attachment.is_none());
    assert!(
        p.scratchpad
            .results
            .entries
            .iter()
            .all(|entry| entry.can_append())
    );
    p.input_limit = InputLimit::CHOICES[1];
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text().matches("hit ").count(), 3);
    assert_eq!(p.draft_text().matches('雪').count(), 6300);
}

#[test]
fn only_the_new_preview_can_be_attached_after_hiding_neighboring_lines() {
    let mut page = page();
    capture(&mut page, SOURCE, "private first\nvalue 50\nprivate tail");
    capture(&mut page, SOURCE, "private second\nvalue 80\nprivate tail");
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let ticket = page.scratchpad.finder.as_ref().unwrap().ticket.clone();
    page.edit_scratchpad(Edit::Query(ticket, "value".into()));
    let stale = attach_match(&page);
    let revision = page.scratchpad.finder.as_ref().unwrap().revision.clone();
    page.edit_scratchpad(Edit::ExcerptMode(revision.clone(), Some(1)));
    page.edit_scratchpad(Edit::ExcerptMode(revision, Some(0)));
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    page.edit_scratchpad(attach_match(&page));
    let revision = page.scratchpad.finder.as_ref().unwrap().revision.clone();
    page.edit_scratchpad(Edit::Step(revision, false));
    page.edit_scratchpad(attach_match(&page));
    let staged = page.attachment.as_deref().unwrap();
    assert!(staged.contains("value 50") && staged.contains("value 80"));
    assert!(!staged.contains("private") && !staged.contains("stdout"));
}

#[test]
fn match_attachments_are_scoped_to_the_current_edit_and_never_the_checked_set() {
    let mut page = page();
    page.question = "Which line?".into();
    let current = capture(&mut page, SOURCE, "needle original-secret");
    capture(&mut page, SOURCE, "unrelated-secret");
    find_in(&mut page, &current, "needle");
    let stale = attach_match(&page);
    type_text(
        &mut page,
        &current,
        "private\none\ntwo\nneedle revised\nfour\nfive\nhidden",
    );
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    page.edit_scratchpad(attach_match(&page));
    let quote = page.draft_text();
    assert!(quote.contains("4: needle revised"));
    for hidden in ["private", "secret", "hidden", "uptime"] {
        assert!(!quote.contains(hidden));
    }
    assert!(page.scratchpad.finder.is_none());
    assert!(page.review.is_none());
    assert_eq!(page.question, "Which line?");
    let (ticket, _) = page.begin("waiting", true);
    page.finish(ticket, Ok(Outcome::Reply(turn().reply)));
    assert!(!page.scratchpad.results.entries[0].included);
    assert!(page.scratchpad.results.entries[1].included);
}

#[test]
fn adding_a_match_keeps_edits_and_retires_only_the_contributing_checks_after_send() {
    let mut page = page();
    page.question = "Compare these warnings".into();
    let one = capture(&mut page, SOURCE, "warning secret");
    let two = capture(&mut page, SOURCE, "warning 2");
    capture(&mut page, SOURCE, "unselected");
    find_in(&mut page, &one, "warning");
    page.edit_scratchpad(attach_match(&page));
    find_in(&mut page, &two, "warning");
    let stale = attach_match(&page);
    *page.attachment.as_mut().unwrap().text_mut() = "edited\r\n[redacted]".into();
    page.edit_scratchpad(stale);
    assert_eq!(page.draft_text(), "edited\r\n[redacted]");
    page.prefs.model = "test/model".into();
    page.review = Some(Review::prepare(Task::Draft, page.prefs.clone(), "example".into()).unwrap());
    let before = page.sequence;
    page.edit_scratchpad(attach_match(&page));
    assert!(page.sequence > before && page.review.is_none());
    assert_eq!(page.question, "Compare these warnings");
    let text = page.draft_text().to_string();
    assert!(text.starts_with("edited\r[redacted]\r\rScratchpad result 2"));
    assert!(text.contains("warning 2") && !text.contains("secret") && !text.contains("unselected"));
    let (ticket, _) = page.begin("waiting", true);
    page.finish(ticket, Ok(Outcome::Reply(turn().reply)));
    let entries = &page.scratchpad.results.entries;
    assert!(!entries[0].included && !entries[1].included && entries[2].included);
}

#[test]
fn neighboring_matches_cannot_restore_deleted_or_masked_rows_even_after_renumbering() {
    let mut p = page();
    let earlier = capture(&mut p, SOURCE, "unrelated");
    let current = capture(&mut p, SOURCE, "hit secret\nremoved\nhit masked\nhit safe");
    find_in(&mut p, &current, "hit");
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().contains("removed"));
    *p.attachment.as_mut().unwrap().text_mut() = "[masked]".into();
    p.edit_scratchpad(Edit::Remove(earlier));
    p.edit_scratchpad(Edit::Select(current.clone(), false));
    p.edit_scratchpad(Edit::Select(current.clone(), true));
    let next = |p: &mut PageState| {
        let revision = p.scratchpad.finder.as_ref().unwrap().revision.clone();
        p.edit_scratchpad(Edit::Step(revision, false));
    };
    next(&mut p);
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), "[masked]");
    next(&mut p);
    let quote = p
        .scratchpad
        .finder
        .as_ref()
        .unwrap()
        .quote(0, &p.scratchpad.results.entries[0], p.input_limit.bytes())
        .unwrap();
    assert!(quote.skipped && quote.text.contains("hit safe"));
    assert!(!quote.text.contains("removed") && !quote.text.contains("hit masked"));
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(
        p.draft_text().replace('\r', "\n"),
        format!("[masked]\n\n{}", quote.text)
    );
    type_text(&mut p, &current, "moved\nhit secret\nhit safe");
    let edited = p.draft_text().to_owned();
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), edited);
    p.detach();
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().contains("hit secret"));
}

#[test]
fn switching_to_all_matches_skips_a_line_already_attached_in_isolation() {
    let mut p = page();
    let current = capture(&mut p, SOURCE, "hit private\r\nother\r\nhit public");
    find_in(&mut p, &current, "hit");
    let mode = |p: &mut PageState, index| {
        let version = p.scratchpad.finder.as_ref().unwrap().revision.clone();
        p.edit_scratchpad(Edit::ExcerptMode(version, Some(index)));
    };
    mode(&mut p, 1);
    p.edit_scratchpad(attach_match(&p));
    *p.attachment.as_mut().unwrap().text_mut() = "[masked]".into();
    mode(&mut p, 2);
    p.edit_scratchpad(attach_match(&p));
    let text = p.draft_text().to_owned();
    assert!(text.starts_with("[masked]") && text.contains("hit public"));
    assert!(!text.contains("private") && !text.contains("other"));
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), text);
}

#[test]
fn matching_windows_obey_the_exact_combined_utf8_limit_and_block_duplicates_and_pending_edits() {
    let mut page = page();
    let one = capture(&mut page, SOURCE, "hit first\n\n\n\n\n\nhit second");
    find_in(&mut page, &one, "hit");
    page.edit_scratchpad(attach_match(&page));
    let quote = page.draft_text().to_owned();
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text(), quote);
    // A removed excerpt stays protected. Exercise the byte boundary with
    // a different hit instead of restoring the original one.
    let revision = page.scratchpad.finder.as_ref().unwrap().revision.clone();
    page.edit_scratchpad(Edit::Step(revision, false));
    let quote = page
        .scratchpad
        .finder
        .as_ref()
        .unwrap()
        .quote(
            0,
            &page.scratchpad.results.entries[0],
            page.input_limit.bytes(),
        )
        .unwrap()
        .text
        .replace('\n', "\r");
    let limit = page.input_limit.bytes();
    let exact = format!("雪\r\n{}", "x".repeat(limit - quote.len() - 2 - 4));
    *page.attachment.as_mut().unwrap().text_mut() = format!("{exact}x");
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text(), format!("{exact}x"));
    *page.attachment.as_mut().unwrap().text_mut() = exact.clone();
    page.redact(redaction::Edit::Toggle);
    page.redact(redaction::Edit::Find("x".into()));
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text(), exact);
    page.redact(redaction::Edit::Toggle);
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text().len(), limit);
    assert!(page.draft_text().ends_with(&quote));
    page.detach();
    assert!(page.scratchpad.results.entries[0].included);
}

#[test]
fn moving_a_match_removing_earlier_rows_or_switching_editor_retires_old_clicks() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "first");
    let current = capture(&mut page, SOURCE, "hit A\n\n\n\n\nhit B");
    find_in(&mut page, &current, "hit");
    let stale = attach_match(&page);
    let panel = page.scratchpad.finder.as_ref().unwrap();
    page.edit_scratchpad(Edit::Step(panel.revision.clone(), false));
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    let stale = attach_match(&page);
    page.edit_scratchpad(Edit::Remove(first));
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    let stale = attach_match(&page);
    page.edit_scratchpad(Edit::Expand(current.clone()));
    assert!(page.scratchpad.finder.is_none());
    find_in(&mut page, &current, "hit");
    page.edit_scratchpad(stale);
    assert!(page.attachment.is_none());
    page.edit_scratchpad(Edit::Remove(current));
    assert!(page.scratchpad.finder.is_none());
    assert!(page.scratchpad.editing.is_none());
}

#[test]
fn a_match_keeps_the_partial_warning_and_cannot_replace_a_different_attachment() {
    let mut page = page();
    page.scratchpad
        .results
        .push(
            "check",
            ReviewedCheck {
                collected_unix_ms: 1_788_888_888_000,
                elapsed_ms: 125,
                stdout: "one\n\n\n\nneedle".into(),
                stderr: String::new(),
                stdout_truncated: true,
                stderr_truncated: false,
                partial: true,
                exit_status: None,
            },
        )
        .unwrap();
    let entry = page.scratchpad.results.entries[0].ticket.clone();
    find_in(&mut page, &entry, "needle");
    page.attachment = Some(Attachment::Command("keep this".into()));
    page.edit_scratchpad(attach_match(&page));
    assert_eq!(page.draft_text(), "keep this");
    page.detach();
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains(progress::PARTIAL));
    assert!(page.draft_text().contains("Capture truncated"));
    assert!(!page.draft_text().contains("Command · check"));
    assert!(!page.scratchpad.results.entries[0].included);
    page.detach();
    capture(&mut page, SOURCE, "needle complete");
    page.edit_scratchpad(Edit::FindAll(page.scratchpad.revision.clone()));
    let panel = page.scratchpad.finder.as_ref().unwrap();
    page.edit_scratchpad(Edit::Query(panel.ticket.clone(), "needle".into()));
    let revision = page.scratchpad.finder.as_ref().unwrap().revision.clone();
    page.edit_scratchpad(Edit::ExcerptMode(revision, Some(3)));
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains("needle complete"));
    assert!(!page.draft_text().contains(progress::PARTIAL));
    let partial = page.scratchpad.results.entries[0].ticket.clone();
    page.edit_scratchpad(Edit::Select(partial, true));
    page.edit_scratchpad(attach_match(&page));
    assert!(page.draft_text().contains(progress::PARTIAL));
    assert!(page.draft_text().contains("Capture truncated"));
    assert_eq!(page.draft_text().matches("needle complete").count(), 1);
}

#[test]
fn viewing_a_result_is_explicit_and_scoped_to_its_completion_notice() {
    let mut page = page();
    let old = capture(&mut page, SOURCE, "first");
    let current = capture(&mut page, SOURCE, "second");
    page.edit_scratchpad(Edit::Dismiss(old.clone()));
    page.edit_scratchpad(Edit::ViewResult(old));
    assert!(page.scratchpad.editing.is_none());

    page.edit_scratchpad(Edit::ViewResult(current.clone()));
    let number = page.scratchpad.editor_number;
    page.edit_scratchpad(Edit::ViewResult(current.clone()));
    assert_eq!(page.scratchpad.editor_number, number);
    type_text(&mut page, &current, "edited");
    assert_eq!(page.scratchpad.results.entries[1].text, "edited");
    assert!(page.attachment.is_none() && page.pending.is_none());
}

#[test]
fn dismissed_and_failed_notices_cannot_reveal_previous_results() {
    let mut page = page();
    let old = capture(&mut page, SOURCE, "first");
    page.edit_scratchpad(Edit::Dismiss(old.clone()));
    page.edit_scratchpad(Edit::ViewResult(old.clone()));
    assert!(page.scratchpad.notice.is_none() && page.scratchpad.editing.is_none());
    page.scratchpad.fail("Stopped".into());
    let failed = page.scratchpad.notice.as_ref().unwrap().ticket.clone();
    page.edit_scratchpad(Edit::ViewResult(old));
    page.edit_scratchpad(Edit::ViewResult(failed));
    assert!(page.scratchpad.editing.is_none());
}

#[test]
fn only_valid_shell_blocks_offer_run() {
    for lang in ["bash", "SH", "ShElL", "zsh"] {
        assert!(eligible(Some(lang), "uptime\n\ndf -h\n"));
    }
    for lang in [
        None,
        Some(""),
        Some("text"),
        Some("fish"),
        Some("pwsh"),
        Some("python"),
    ] {
        assert!(!eligible(lang, "uptime"));
    }
    for text in [
        "",
        "   \n",
        "uptime\r\ndf",
        "echo \x1b[0m",
        "echo a\0b",
        "echo a\u{202e}b",
    ] {
        assert!(!eligible(Some("bash"), text));
    }
    assert!(!eligible(Some("sh"), &"x".repeat(4097)));
    assert!(!eligible(Some("sh"), &"uptime\n".repeat(33)));
}

#[test]
fn run_requires_the_current_confirmation_command_and_capture_limit() {
    let ticket = Arc::new(());
    let original: Arc<str> = "uptime".into();
    let mut state = State {
        draft: Some(Draft {
            saved: None,
            sets: Default::default(),
            values: None,
            choices: None,
            ticket: ticket.clone(),
            target: Destination {
                source: SOURCE,
                tab: 1,
                group: 2,
                label: "test".into(),
                fingerprint: "fixture".into(),
            },
            commands: vec![original.clone()],
            previous: Default::default(),
        }),
        ..Default::default()
    };
    assert_eq!(
        state.reviewed(&ticket, std::slice::from_ref(&original)),
        Some(SOURCE)
    );
    assert_eq!(
        state.reviewed(&Arc::new(()), std::slice::from_ref(&original)),
        None
    );
    let edited: Arc<str> = "uptime -p\n  df -h".into();
    state.draft.as_mut().unwrap().commands[0] = edited.clone();
    assert_eq!(
        state.reviewed(&ticket, std::slice::from_ref(&original)),
        None
    );
    assert_eq!(state.reviewed(&ticket, &[Arc::from(edited.as_ref())]), None);
    assert_eq!(
        state.reviewed(&ticket, std::slice::from_ref(&edited)),
        Some(SOURCE)
    );
    state.changed_limit();
    assert_eq!(state.reviewed(&ticket, std::slice::from_ref(&edited)), None);
    let fresh = state.draft.as_ref().unwrap().ticket.clone();
    assert_eq!(
        state.reviewed(&fresh, std::slice::from_ref(&edited)),
        Some(SOURCE)
    );
    let hidden: Arc<str> = "uptime\n\u{200b}df".into();
    state.draft.as_mut().unwrap().commands[0] = hidden.clone();
    assert_eq!(state.reviewed(&fresh, std::slice::from_ref(&hidden)), None);
    state.dismiss();
    assert_eq!(state.reviewed(&fresh, std::slice::from_ref(&edited)), None);
}

#[test]
fn group_run_requires_the_exact_order_and_current_review_of_every_command() {
    let mut page = page();
    let start = Arc::new(());
    let first = Arc::<str>::from("vmstat 1 3");
    page.scratchpad.draft = Some(Draft {
        saved: None,
        sets: Default::default(),
        values: None,
        choices: None,
        ticket: start.clone(),
        target: Destination {
            source: SOURCE,
            tab: 1,
            group: 2,
            label: "sample".into(),
            fingerprint: "fp".into(),
        },
        commands: vec![first.clone()],
        previous: Default::default(),
    });
    let snapshot = |page: &PageState| {
        let draft = page.scratchpad.draft.as_ref().unwrap();
        (draft.ticket.clone(), draft.commands.clone())
    };
    page.edit_check_review(Edit::AddCheck(start.clone()));
    let (next, blank) = snapshot(&page);
    assert!(page.scratchpad.reviewed(&start, &[first]).is_none());
    assert!(page.scratchpad.reviewed(&next, &blank).is_none());
    for invalid in ["vmstat 1 3", " \n", "pidstat\u{202e}"] {
        page.edit_check_review(Edit::Command(next.clone(), 1, invalid.into()));
        assert!(
            page.scratchpad
                .reviewed(&next, &snapshot(&page).1)
                .is_none()
        );
    }
    page.edit_check_review(Edit::Command(next.clone(), 1, "mpstat 1 3".into()));
    let (_, pair) = snapshot(&page);
    assert_eq!(page.scratchpad.reviewed(&next, &pair), Some(SOURCE));
    assert!(page.scratchpad.reviewed(&next, &pair[..1]).is_none());
    assert!(
        page.scratchpad
            .reviewed(&next, &[pair[1].clone(), pair[0].clone()])
            .is_none()
    );
    page.edit_check_review(Edit::Command(next.clone(), 1, "pidstat 1 3".into()));
    assert!(page.scratchpad.reviewed(&next, &pair).is_none());
    page.edit_check_review(Edit::AddCheck(next.clone()));
    let (third, _) = snapshot(&page);
    page.edit_check_review(Edit::Command(third.clone(), 2, "mpstat 1 3".into()));
    page.edit_check_review(Edit::AddCheck(third.clone()));
    let (_, commands) = snapshot(&page);
    assert_eq!(commands.len(), 3);
    assert_eq!(page.scratchpad.reviewed(&third, &commands), Some(SOURCE));
    page.scratchpad.origin = Some((SOURCE.0, SOURCE.1 + 1));
    assert_eq!(page.scratchpad.reviewed(&third, &commands), None);
    page.scratchpad.origin = None;
    for _ in 0..10 {
        capture(&mut page, SOURCE, "prior");
    }
    assert_eq!(page.scratchpad.reviewed(&third, &commands), None);
    page.edit_check_review(Edit::RemoveCheck(third.clone(), 1));
    page.edit_check_review(Edit::Command(third.clone(), 1, "retired".into()));
    let (current, pair) = snapshot(&page);
    assert!(Arc::ptr_eq(&pair[1], &commands[2]));
    assert_eq!(page.scratchpad.reviewed(&current, &pair), Some(SOURCE));
    page.edit_check_review(Edit::Cancel(current.clone()));
    assert!(page.scratchpad.reviewed(&current, &pair).is_none());
}

#[test]
fn one_failed_channel_does_not_replace_or_reorder_the_successful_results() {
    let mut page = page();
    capture(&mut page, SOURCE, "prior");
    let done = |command: &str, exit_status| {
        Ok(Completed {
            command: command.into(),
            source: SOURCE,
            check: ReviewedCheck {
                collected_unix_ms: 1_788_888_888_000,
                elapsed_ms: 125,
                stdout: format!("from {command}"),
                stderr: String::new(),
                exit_status: Some(exit_status),
                stdout_truncated: false,
                stderr_truncated: false,
                partial: false,
            },
        })
    };
    page.scratchpad.finish_group(vec![
        done("one", 0),
        Err("closed\u{202e}channel".into()),
        done("three", 7),
    ]);
    let entries = &page.scratchpad.results.entries;
    assert_eq!(entries.len(), 3);
    assert!(entries[0].text.contains("prior"));
    assert!(entries[1].text.contains("from one"));
    assert!(entries[2].text.contains("from three") && entries[2].text.contains("exit 7"));
    let notice = page.scratchpad.notice.as_ref().unwrap();
    assert!(notice.message.contains("Check 2 · No result"));
    assert!(notice.message.contains("Check 3 · Result 3"));
    assert!(!notice.message.contains('\u{202e}'));
    assert!(Arc::ptr_eq(&notice.ticket, &entries[1].ticket));
    assert!(page.attachment.is_none() && page.review.is_none());
}

#[test]
fn compare_selected_stages_only_the_current_edited_changes_and_never_a_stale_preview() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "hidden original");
    let ignored = capture(&mut page, SOURCE, "never selected");
    let last = capture(&mut page, SOURCE, "later original");
    let compare =
        |p: &mut PageState| p.edit_scratchpad(Edit::Compare(p.scratchpad.revision.clone()));
    compare(&mut page);
    assert!(page.scratchpad.comparison.is_none());
    page.edit_scratchpad(Edit::Select(ignored.clone(), false));
    page.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut page, &first, "common\rused 41%\rtmpfs");
    page.edit_scratchpad(Edit::Expand(last.clone()));
    type_text(&mut page, &last, "common\rused 87%\rtmpfs");
    compare(&mut page);
    let stale = page.scratchpad.revision.clone();
    assert!(page.scratchpad.comparison.is_some());
    type_text(&mut page, &last, "common\rused 95%\rtmpfs");
    assert!(page.scratchpad.comparison.is_none());
    compare(&mut page);
    page.edit_scratchpad(Edit::AttachChanges(stale));
    assert!(page.attachment.is_none());
    page.question = "Which line changed?".into();
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    assert_eq!(page.question, "Which line changed?");
    let staged = page.attachment.as_deref().unwrap();
    for label in ["- result 1", "+ result 3", "- 2: used 41%", "+ 2: used 95%"] {
        assert!(staged.contains(label), "{staged}");
    }
    for omitted in [
        "original",
        "uptime",
        "87%",
        "tmpfs",
        "common",
        "never selected",
    ] {
        assert!(!staged.contains(omitted));
    }
    assert!(page.scratchpad.comparison.is_none());
    page.edit_scratchpad(Edit::Select(ignored, true));
    page.scratchpad.finish_attachment(true);
    assert_eq!(
        page.scratchpad
            .results
            .entries
            .iter()
            .map(|e| e.included)
            .collect::<Vec<_>>(),
        [false, true, false]
    );
}

#[test]
fn swapping_a_comparison_keeps_pair_choices_and_retires_the_previous_preview() {
    let mut page = page();
    let current = capture_command(&mut page, SOURCE, "df", "private");
    capture_command(&mut page, SOURCE, "free", "omit current");
    capture_command(&mut page, SOURCE, "free", "omit baseline");
    capture_command(&mut page, SOURCE, "df", "baseline");
    page.edit_scratchpad(Edit::Expand(current.clone()));
    let edited = page.scratchpad.results.entries[0]
        .text
        .replace("private", "current");
    type_text(&mut page, &current, &edited);
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    let all = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::SelectPair(all.clone(), 1, false));
    let initial = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::SwapSides(all));
    page.edit_scratchpad(Edit::SwapSides(initial.clone()));
    // A stale toggle, attachment or second swap must not alter the new preview.
    page.edit_scratchpad(Edit::SelectPair(initial.clone(), 1, true));
    page.edit_scratchpad(Edit::AttachChanges(initial.clone()));
    page.edit_scratchpad(Edit::SwapSides(initial));
    assert!(page.attachment.is_none());
    assert_eq!(page.scratchpad.results.entries[0].text, edited);
    assert!(page.scratchpad.results.entries.iter().all(|e| e.included));
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let diff = page.attachment.as_deref().unwrap();
    assert!(diff.contains("- result 4 · + result 1"));
    assert!(diff.contains("- 4: baseline"), "{diff}");
    assert!(diff.contains("+ 4: current"), "{diff}");
    assert!(!diff.contains("private") && !diff.contains("omit"));
    page.scratchpad.finish_attachment(true);
    assert_eq!(
        page.scratchpad
            .results
            .entries
            .iter()
            .map(|e| e.included)
            .collect::<Vec<_>>(),
        [false, true, true, false]
    );
}

#[test]
fn a_late_change_survives_staging_without_the_common_prefix_or_tail() {
    let mut page = page();
    for reading in ["used=41", "used=87"] {
        let key = capture(&mut page, SOURCE, "original");
        page.edit_scratchpad(Edit::Expand(key.clone()));
        let row = format!(
            "private-head{}{reading}{}private-tail",
            "雪".repeat(4096),
            "x".repeat(4096)
        );
        type_text(&mut page, &key, &row);
    }
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let text = page.attachment.as_deref().unwrap();
    assert!(text.contains("used=41") && text.contains("used=87"));
    assert_eq!(text.matches("earlier bytes omitted").count(), 2);
    assert_eq!(text.matches("bytes omitted").count(), 4);
    assert!(!text.contains("private-") && !text.contains("original"));
}

#[test]
fn selecting_latest_pairs_rejects_stale_actions_and_keeps_the_staged_copy() {
    let mut page = page();
    let select = |p: &PageState| {
        Edit::SelectGroup(p.scratchpad.revision.clone(), results::Group::LatestPairs)
    };
    capture(&mut page, SOURCE, "first");
    capture_command(&mut page, SOURCE, "free", "other");
    page.edit_scratchpad(select(&page));
    assert!(page.scratchpad.results.entries.iter().all(|e| e.included));
    let stale = select(&page);
    capture(&mut page, SOURCE, "second");
    capture(&mut page, SOURCE, "third");
    page.edit_scratchpad(stale);
    assert!(page.scratchpad.results.entries.iter().all(|e| e.included));
    include(&mut page, false);
    let copy = page.draft_text().to_owned();
    assert!(copy.contains("other"));
    page.edit_scratchpad(select(&page));
    let pair = page.scratchpad.results.pairs().unwrap()[0];
    assert_eq!(pair.map(|(index, _)| index), [2, 3]);
    assert_eq!(page.draft_text(), copy);
    assert!(page.scratchpad.comparison.is_none());
}

#[test]
fn pairs_follow_the_original_command_even_when_the_second_group_is_reordered() {
    let mut page = page();
    let first = capture_command(&mut page, SOURCE, "df -h", "secret\ncommon");
    capture_command(&mut page, SOURCE, "free -m", "unchanged");
    capture_command(&mut page, SOURCE, "free -m", "unchanged");
    capture_command(&mut page, SOURCE, "df -h", "after\ncommon");
    let compare =
        |p: &mut PageState| p.edit_scratchpad(Edit::Compare(p.scratchpad.revision.clone()));
    compare(&mut page);
    let stale = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::Expand(first.clone()));
    let edited = page.scratchpad.results.entries[0]
        .text
        .replace("secret", "before");
    type_text(&mut page, &first, &edited);
    assert!(page.scratchpad.comparison.is_none());
    compare(&mut page);
    page.edit_scratchpad(Edit::AttachChanges(stale));
    assert!(page.attachment.is_none());
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let text = page.attachment.as_deref().unwrap();
    for expected in [
        "- result 1 · + result 4",
        "- result 2 · + result 3",
        "before",
        "after",
        "identical",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    for omitted in ["secret", "common", "unchanged"] {
        assert!(!text.contains(omitted), "{text}");
    }
}

#[test]
fn comparison_only_retires_the_pairs_that_were_attached() {
    let mut page = page();
    for reading in ["early", "late"] {
        for command in ["swap", "cpu", "disk"] {
            capture_command(&mut page, SOURCE, command, &format!("{command}-{reading}"));
        }
    }
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    let all = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::SelectPair(all.clone(), 1, false));
    page.edit_scratchpad(Edit::SelectPair(all.clone(), 2, false));
    page.edit_scratchpad(Edit::AttachChanges(all));
    assert!(page.attachment.is_none());
    assert!(page.scratchpad.results.entries.iter().all(|e| e.included));
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let text = page.attachment.as_deref().unwrap();
    assert!(text.contains("swap-early") && text.contains("disk-late"));
    assert!(!text.contains("cpu") && !text.contains("result 5"));
    assert_eq!(text.matches("Scratchpad comparison").count(), 2);
    page.scratchpad.finish_attachment(true);
    assert_eq!(
        page.scratchpad
            .results
            .entries
            .iter()
            .map(|e| e.included)
            .collect::<Vec<_>>(),
        [false, true, false, false, true, false]
    );
}

#[test]
fn pair_selection_rechecks_size_and_requires_an_actual_change() {
    let mut page = page();
    page.input_limit = InputLimit::CHOICES[0];
    for reading in ["first", "second"] {
        capture_command(
            &mut page,
            SOURCE,
            "large",
            &format!("{reading} {}\n", "x".repeat(250)).repeat(500),
        );
        capture_command(&mut page, SOURCE, "small", reading);
        capture_command(&mut page, SOURCE, "static", "unchanged");
    }
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    let fits = |p: &PageState| {
        p.scratchpad
            .comparison
            .as_ref()
            .unwrap()
            .fits(p.input_limit.bytes())
    };
    let set = |p: &mut PageState, index, selected| {
        p.edit_scratchpad(Edit::SelectPair(
            p.scratchpad.revision.clone(),
            index,
            selected,
        ))
    };
    assert!(!fits(&page));
    set(&mut page, 0, false);
    assert!(fits(&page));
    set(&mut page, 1, false);
    assert!(!fits(&page));
    set(&mut page, 2, false);
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    assert!(page.attachment.is_none());
    set(&mut page, 1, true);
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let text = page.attachment.as_deref().unwrap();
    assert!(text.contains("- result 2 · + result 5") && !text.contains("identical"));
}

#[test]
fn paired_comparisons_reject_ambiguous_commands_and_forged_headers() {
    let mut page = page();
    for cmd in ["df", "df", "df", "free"] {
        capture_command(&mut page, SOURCE, cmd, "row");
    }
    let results = &mut page.scratchpad.results;
    assert!(results.pairs().is_none());
    let duplicate = results.entries[2].ticket.clone();
    results.remove(&duplicate);
    results
        .push(
            "free",
            ReviewedCheck {
                collected_unix_ms: 1_788_888_888_000,
                elapsed_ms: 125,
                stdout: "partial".into(),
                stderr: String::new(),
                stdout_truncated: true,
                stderr_truncated: false,
                partial: true,
                exit_status: None,
            },
        )
        .unwrap();
    let partial = results.entries[3].ticket.clone();
    assert!(results.pairs().is_none());
    results.include(&partial, true);
    let (preview, _) = comparison::Preview::build(results.pairs().unwrap()).into_attachment();
    assert!(preview.contains(progress::PARTIAL));
    assert!(preview.contains("Result 4 · Capture truncated"));
    let first = results.entries[0].ticket.clone();
    let original = results.entries[0].text.clone();
    results.edit(&first, "removed".into());
    results.edit(&first, original);
    assert!(results.pairs().is_none());
}

#[test]
fn comparison_uses_the_input_limit_and_marks_large_or_clipped_changes() {
    let mut page = page();
    let a = capture(&mut page, SOURCE, &("旧".repeat(900) + "\n").repeat(1100));
    let b = capture(&mut page, SOURCE, &"small\n".repeat(1100));
    page.input_limit = InputLimit::CHOICES[0];
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    let first = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::AttachChanges(first.clone()));
    assert!(page.attachment.is_none());
    page.change_input_limit(InputLimit::CHOICES[4]);
    page.edit_scratchpad(Edit::AttachChanges(first));
    assert!(page.attachment.is_none());
    page.edit_scratchpad(Edit::AttachChanges(page.scratchpad.revision.clone()));
    let staged = page.attachment.as_deref().unwrap();
    assert!(staged.contains("unmatched sections"));
    assert!(staged.contains("changed lines were omitted"));
    assert!(staged.contains("bytes omitted"));
    page.detach();
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    page.edit_scratchpad(Edit::Select(b, false));
    assert!(page.scratchpad.comparison.is_none());
    page.edit_scratchpad(Edit::Remove(a));
    assert!(page.scratchpad.results.pairs().is_none());
}

#[test]
fn reviewed_repeat_uses_only_the_selected_original_commands_on_the_same_connection() {
    let mut page = page();
    let first = capture_command(&mut page, SOURCE, "df -h", "Command · misleading");
    let middle = capture_command(&mut page, SOURCE, "uptime", "load");
    capture_command(&mut page, SOURCE, "vmstat 1 3", "sample");
    let repeat = |p: &PageState| Edit::RecheckSelected(p.scratchpad.revision.clone());
    let stale = repeat(&page);
    assert_eq!(page.repeat_count(), Some(3));
    page.edit_scratchpad(Edit::Select(middle.clone(), false));
    assert!(page.check_plan(stale).is_none());
    assert_eq!(page.repeat_count(), Some(2));
    let (source, commands) = page.check_plan(repeat(&page)).unwrap();
    assert_eq!(source, SOURCE);
    assert_eq!(
        commands,
        vec![Arc::<str>::from("df -h"), "vmstat 1 3".into()]
    );
    assert!(page.pending.is_none() && page.attachment.is_none());
    assert!(page.scratchpad.draft.is_none());
    page.scratchpad.triage = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(page.check_plan(repeat(&page)).is_none());
    page.scratchpad.triage = Some(SOURCE);
    page.edit_scratchpad(Edit::Expand(first.clone()));
    let text = page.scratchpad.results.entries[0].text.clone();
    type_text(&mut page, &first, &(text + "\rCommand · other"));
    assert_eq!(page.check_plan(repeat(&page)).unwrap().1, commands);
    type_text(&mut page, &first, "Command · other\rnew");
    assert!(page.check_plan(repeat(&page)).is_none());
    page.edit_scratchpad(Edit::Select(first, false));
    assert_eq!(page.repeat_count(), None);
    page.edit_scratchpad(Edit::Select(middle, true));
    assert_eq!(page.repeat_count(), Some(2));
    page.edit_scratchpad(Edit::Compare(page.scratchpad.revision.clone()));
    assert!(page.check_plan(repeat(&page)).is_none());
}

#[test]
fn grouped_recheck_preserves_an_edited_baseline_until_explicit_append() {
    let mut page = page();
    page.question = "What changed?".into();
    capture_command(&mut page, SOURCE, "vmstat 1 3", "private baseline");
    capture_command(&mut page, SOURCE, "mpstat 1 3", "private baseline");
    let repeat = |p: &PageState| Edit::RecheckSelected(p.scratchpad.revision.clone());
    let stale = repeat(&page);
    include(&mut page, false);
    let masked = "Command · never run this\r[masked baseline]";
    *page.attachment.as_mut().unwrap().text_mut() = masked.into();
    assert!(page.check_plan(stale).is_none());
    assert!(!page.can_attach_scratchpad());
    assert!(page.selected_addition().is_err());
    let (source, commands) = page.check_plan(repeat(&page)).unwrap();
    assert_eq!(source, SOURCE);
    assert_eq!(
        commands,
        vec![Arc::<str>::from("vmstat 1 3"), "mpstat 1 3".into()]
    );
    assert!(page.pending.is_none() && !page.scratchpad.busy());
    assert_eq!(page.draft_text(), masked);
    capture_command(&mut page, source, &commands[0], "memory after");
    capture_command(&mut page, source, &commands[1], "cpu after");
    assert_eq!(page.draft_text(), masked);
    let addition = page.selected_addition().unwrap();
    assert_eq!(addition.indices, [2, 3]);
    page.edit_scratchpad(Edit::AppendSelected(
        page.scratchpad.revision.clone(),
        addition.target,
    ));
    let draft = page.draft_text();
    assert!(draft.starts_with(masked) && !draft.contains("private baseline"));
    assert!(draft.contains("memory after") && draft.contains("cpu after"));
    assert_eq!(page.question, "What changed?");
    assert!(page.pending.is_none() && page.selected_addition().is_err());
}

#[test]
fn staged_recheck_revalidates_the_editor_connection_and_pending_actions() {
    let mut page = page();
    capture(&mut page, SOURCE, "private");
    capture_command(&mut page, SOURCE, "df -h", "disk");
    include(&mut page, false);
    let revision = page.scratchpad.revision.clone();
    let repeat = || Edit::RecheckSelected(revision.clone());
    assert!(page.check_plan(repeat()).is_some());
    page.scratchpad.triage = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(page.check_plan(repeat()).is_none());
    page.scratchpad.triage = Some(SOURCE);
    page.edit_primary = true;
    assert!(page.check_plan(repeat()).is_none());
    page.edit_primary = false;
    page.redact(redaction::Edit::Toggle);
    page.redact(redaction::Edit::Find("private".into()));
    assert!(page.redaction_pending() && page.check_plan(repeat()).is_none());
    page.redact(redaction::Edit::Toggle);
    assert!(page.check_plan(repeat()).is_some());
    let ticket = request_removal(&mut page, results::Scope::All);
    assert!(page.check_plan(repeat()).is_none());
    page.edit_scratchpad(Edit::FinishRemoval(ticket, false));
    page.attachment = Some(Attachment::Command("keep this".into()));
    assert_eq!(page.repeat_count(), None);
    assert!(page.check_plan(repeat()).is_none());
}

#[test]
fn repeating_does_not_silently_drop_a_fourth_check_or_bypass_capacity() {
    let mut page = page();
    for _ in 0..4 {
        capture(&mut page, SOURCE, "reading");
    }
    assert_eq!(page.repeat_count(), None);
    let selected = Edit::RecheckSelected(page.scratchpad.revision.clone());
    assert!(page.check_plan(selected).is_none());
    for _ in 4..results::MAX_CHECKS - 1 {
        capture(&mut page, SOURCE, "reading");
    }
    assert_eq!(page.scratchpad.capacity(), 1);
    for index in 2..page.scratchpad.results.entries.len() {
        let ticket = page.scratchpad.results.entries[index].ticket.clone();
        page.edit_scratchpad(Edit::Select(ticket, false));
    }
    assert_eq!(page.repeat_count(), Some(2));
    let pair = Edit::RecheckSelected(page.scratchpad.revision.clone());
    assert!(page.check_plan(pair).is_none());
    let last = page
        .scratchpad
        .results
        .entries
        .last()
        .unwrap()
        .ticket
        .clone();
    page.edit_scratchpad(Edit::Remove(last));
    let pair = Edit::RecheckSelected(page.scratchpad.revision.clone());
    assert_eq!(page.check_plan(pair).unwrap().1.len(), 2);
}

#[test]
fn repeat_is_bound_to_the_open_result_revision_and_original_connection() {
    let mut page = page();
    let ticket = capture(&mut page, SOURCE, "Command · never run this");
    page.edit_scratchpad(Edit::Expand(ticket.clone()));
    let generation = page.scratchpad.editor_number;
    let revision = page.scratchpad.revision.clone();
    let repeat = || Edit::Recheck(ticket.clone(), generation, revision.clone());
    let (source, command) = page.check_draft(repeat()).unwrap();
    assert_eq!(source, SOURCE);
    assert_eq!(&*command, "uptime");
    assert!(page.scratchpad.draft.is_none());
    page.scratchpad.triage = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(page.check_draft(repeat()).is_none());
    page.scratchpad.triage = Some(SOURCE);
    page.edit_scratchpad(Edit::Expand(ticket.clone()));
    assert!(page.check_draft(repeat()).is_none());
    page.edit_scratchpad(Edit::Expand(ticket.clone()));
    assert!(page.check_draft(repeat()).is_none());
    let generation = page.scratchpad.editor_number;
    let fresh = || Edit::Recheck(ticket.clone(), generation, revision.clone());
    assert!(page.check_draft(fresh()).is_some());
    page.scratchpad.changed_limit();
    assert!(page.check_draft(fresh()).is_none());
    page.edit_scratchpad(Edit::Remove(ticket.clone()));
    assert!(page.check_draft(fresh()).is_none());
}

#[test]
fn checks_span_only_current_complete_replies_with_the_most_recent_copy_first() {
    let formatted = |checks: Vec<Arc<str>>| {
        let item = turn();
        item.formatted.get_or_init(|| Formatted {
            view: View::empty(),
            outline: Default::default(),
            snippets: checks.clone(),
            checks,
            commands: Vec::new(),
        });
        item
    };
    let mut page = page();
    page.scratchpad.triage = Some(SOURCE);
    let old: Arc<str> = "uptime".into();
    let fresh: Arc<str> = "uptime".into();
    let disk: Arc<str> = "df -h".into();
    let cpu: Arc<str> = "mpstat".into();
    page.turns[0] = formatted(vec![old.clone()]);
    let seq = page.sequence;
    assert!(page.reply_choices(SOURCE, seq, 1, &old).is_none());
    page.turns.push(formatted(vec![]));
    let earlier = page.reply_choices(SOURCE, seq, 2, &old).unwrap();
    assert_eq!(earlier.entries, [(1, old.clone())]);
    page.turns[0] = formatted(vec![old.clone(), disk.clone()]);
    page.turns
        .push(formatted(vec![fresh.clone(), cpu.clone(), "uptime".into()]));
    let mut truncated = formatted(vec!["never-run".into(), "uptime".into()]);
    truncated.reply.truncated = true;
    page.turns.push(truncated);
    assert!(page.reply_choices(SOURCE, seq, 4, &old).is_none());
    let offered = page.reply_choices(SOURCE, seq, 4, &fresh).unwrap();
    assert_eq!(
        offered.entries,
        [(3, fresh.clone()), (3, cpu.clone()), (1, disk.clone())]
    );
    assert!(Arc::ptr_eq(&offered.entries[0].1, &fresh));
    let ticket = Arc::new(());
    page.scratchpad.draft = Some(Draft {
        target: Destination {
            source: SOURCE,
            tab: 1,
            group: 2,
            label: "test".into(),
            fingerprint: "fp".into(),
        },
        ticket: ticket.clone(),
        saved: None,
        sets: Default::default(),
        values: None,
        choices: Some(offered),
        commands: Vec::new(),
        previous: Default::default(),
    });
    for index in [2, 0] {
        page.edit_check_review(Edit::ToggleChoice(ticket.clone(), index, true));
    }
    let chosen = vec![fresh.clone(), disk.clone()];
    let review = || Edit::ReviewChoices(ticket.clone(), chosen.clone());
    let draft = page.scratchpad.draft.as_ref().unwrap();
    assert!(choices::same_commands(&draft.commands, &chosen));
    assert!(page.scratchpad.reviewed(&ticket, &chosen).is_none());
    // A new prose-only turn does not change the first snippet pointer.
    page.turns.push(formatted(Vec::new()));
    assert!(page.reply_choices(SOURCE, seq, 4, &fresh).is_none());
    page.edit_check_review(review());
    page.turns.pop();
    page.sequence += 1;
    assert!(page.reply_choices(SOURCE, seq, 4, &fresh).is_none());
    page.edit_check_review(review());
    page.sequence = seq;
    // Even a replaced earlier command with the same text retires the selection.
    page.turns[0] = formatted(vec!["df -h".into()]);
    page.edit_check_review(review());
    assert!(page.scratchpad.draft.as_ref().unwrap().choices.is_some());
    page.turns[0] = formatted(vec![disk]);
    page.edit_check_review(review());
    let draft = page.scratchpad.draft.as_ref().unwrap();
    assert!(draft.choices.is_none());
    assert_eq!(
        page.scratchpad.reviewed(&draft.ticket, &chosen),
        Some(SOURCE)
    );
}

#[test]
fn reply_choices_require_the_same_commands_and_a_fresh_editable_review() {
    let mut page = page();
    page.scratchpad.triage = Some(SOURCE);
    let first: Arc<str> = "uptime".into();
    let second: Arc<str> = "df -h".into();
    let choices = vec![
        first.clone(),
        second.clone(),
        "free -h".into(),
        "vmstat".into(),
    ];
    let mut checks = choices.clone();
    checks.push("uptime".into());
    page.turns[0].formatted.get_or_init(|| Formatted {
        view: View::empty(),
        outline: Default::default(),
        snippets: checks.clone(),
        checks,
        commands: Vec::new(),
    });
    let sequence = page.sequence;
    assert!(
        page.reply_choices(SOURCE, sequence, 1, &Arc::from("uptime"))
            .is_none()
    );
    assert!(
        page.reply_choices((SOURCE.0, 9), sequence, 1, &first)
            .is_none()
    );
    page.turns[0].reply.truncated = true;
    assert!(page.reply_choices(SOURCE, sequence, 1, &first).is_none());
    page.turns[0].reply.truncated = false;
    let offered = page.reply_choices(SOURCE, sequence, 1, &first).unwrap();
    assert_eq!(offered.entries.len(), choices.len());
    for ((reply, command), expected) in offered.entries.iter().zip(&choices) {
        assert_eq!(*reply, 1);
        assert!(Arc::ptr_eq(command, expected));
    }
    let ticket = Arc::new(());
    page.scratchpad.draft = Some(Draft {
        target: Destination {
            source: SOURCE,
            tab: 1,
            group: 2,
            label: "test".into(),
            fingerprint: "fp".into(),
        },
        ticket: ticket.clone(),
        choices: Some(offered),
        saved: None,
        sets: Default::default(),
        values: None,
        commands: Vec::new(),
        previous: Default::default(),
    });
    let pick = |index, checked| Edit::ToggleChoice(ticket.clone(), index, checked);
    let review = || Edit::ReviewChoices(ticket.clone(), vec![first.clone(), second.clone()]);
    page.edit_check_review(pick(1, true));
    page.edit_check_review(pick(0, true));
    page.edit_check_review(pick(2, true));
    page.edit_check_review(pick(3, true));
    page.edit_check_review(review());
    let draft = page.scratchpad.draft.as_ref().unwrap();
    assert!(choices::same_commands(&draft.commands, &choices[..3]));
    assert!(page.scratchpad.reviewed(&ticket, &draft.commands).is_none());
    page.edit_check_review(pick(2, false));
    page.edit_check_review(Edit::Command(ticket.clone(), 0, "stale".into()));
    page.edit_check_review(Edit::ReviewChoices(
        ticket.clone(),
        vec!["uptime".into(), second.clone()],
    ));
    page.turns.push(turn());
    page.edit_check_review(review());
    page.turns.pop();
    page.scratchpad.triage = None;
    page.edit_check_review(review());
    assert!(page.scratchpad.draft.as_ref().unwrap().choices.is_some());
    page.scratchpad.triage = Some(SOURCE);
    page.edit_check_review(review());
    page.edit_check_review(pick(0, false));
    let draft = page.scratchpad.draft.as_ref().unwrap();
    assert!(draft.choices.is_none());
    assert!(page.scratchpad.reviewed(&ticket, &choices[..2]).is_none());
    assert_eq!(
        page.scratchpad.reviewed(&draft.ticket, &choices[..2]),
        Some(SOURCE)
    );
}

#[test]
fn shared_check_values_require_a_new_review_and_preserve_undo_for_each_line() {
    use command_template::Action;
    let mut page = page();
    let commands: Vec<Arc<str>> = vec![
        "status {{unit}}".into(),
        "logs {{unit}}".into(),
        "uptime".into(),
    ];
    let before = Arc::new(());
    page.scratchpad.draft = Some(Draft {
        saved: None,
        sets: Default::default(),
        values: None,
        choices: None,
        ticket: before.clone(),
        target: Destination {
            source: SOURCE,
            tab: 1,
            group: 2,
            label: "sample".into(),
            fingerprint: "fp".into(),
        },
        commands: commands.clone(),
        previous: Default::default(),
    });
    let draft = |p: &PageState| p.scratchpad.draft.as_ref().unwrap().ticket.clone();
    page.edit_check_review(Edit::FillChecks(before.clone(), vec![commands[0].clone()]));
    assert!(Arc::ptr_eq(&before, &draft(&page)));
    page.edit_check_review(Edit::FillChecks(before.clone(), commands.clone()));
    let filling = draft(&page);
    assert!(page.scratchpad.reviewed(&before, &commands).is_none());
    assert!(page.scratchpad.reviewed(&filling, &commands).is_none());
    page.edit_check_review(Edit::Command(before.clone(), 1, "stale".into()));
    page.edit_check_review(Edit::CheckValue(
        filling.clone(),
        Action::FillText(0, "api".into()),
    ));
    page.edit_check_review(Edit::CheckValue(
        filling.clone(),
        Action::ApplyFill("stale".into()),
    ));
    assert!(Arc::ptr_eq(&filling, &draft(&page)));
    page.edit_check_review(Edit::CheckValue(
        filling.clone(),
        Action::ApplyFill("status api\nlogs api\nuptime".into()),
    ));
    let updated = page.scratchpad.draft.as_ref().unwrap();
    assert_eq!(updated.previous[0], Some(commands[0].clone()));
    assert_eq!(updated.previous[1], Some(commands[1].clone()));
    assert!(updated.previous[2].is_none());
    assert!(Arc::ptr_eq(&commands[2], &updated.commands[2]));
    assert_eq!(updated.commands[1].as_ref(), "logs api");
    let now = updated.ticket.clone();
    let lines = updated.commands.clone();
    assert!(page.scratchpad.reviewed(&filling, &lines).is_none());
    assert!(page.scratchpad.reviewed(&now, &commands).is_none());
    assert_eq!(page.scratchpad.reviewed(&now, &lines), Some(SOURCE));
    page.edit_check_review(Edit::Alternative(now, 0, lines[0].clone()));
    assert_eq!(
        page.scratchpad.draft.as_ref().unwrap().commands[0],
        commands[0]
    );
}

#[test]
fn custom_checks_start_blank_and_are_bound_to_the_original_follow_up_and_connection() {
    let mut page = page();
    page.question = "keep this question".into();
    let sequence = page.sequence;
    let custom = || Edit::Custom {
        source: SOURCE,
        sequence,
        turns: 1,
    };
    assert!(page.check_draft(custom()).is_none());
    page.linked = Some(link::Destination::Ssh(SOURCE));
    assert!(page.check_draft(custom()).is_none());
    page.link_commands = true;
    let (source, draft) = page.check_draft(custom()).unwrap();
    assert_eq!(source, SOURCE);
    assert!(draft.is_empty() && ReviewedCheck::validate(&draft).is_err());
    assert_eq!(page.question, "keep this question");
    assert!(
        page.check_draft(Edit::Review(Arc::from("uptime")))
            .is_none()
    );
    page.linked = None;
    page.scratchpad.triage = Some((SOURCE.0, SOURCE.1 + 1));
    assert!(page.check_draft(custom()).is_none());
    page.scratchpad.triage = Some(SOURCE);
    assert!(page.check_draft(custom()).is_some());
    page.turns.push(turn());
    assert!(page.check_draft(custom()).is_none());
    page.turns.pop();
    page.sequence += 1;
    assert!(page.check_draft(custom()).is_none());
}

#[test]
fn whole_and_excerpt_callbacks_obey_the_reviewed_limit_without_mutating_the_result() {
    let mut page = page();
    let entry = capture(&mut page, SOURCE, "private argument");
    let text = format!(
        "head{}middle{}tail",
        "雪".repeat(45_000),
        "雪".repeat(45_000)
    );
    page.edit_scratchpad(Edit::Expand(entry.clone()));
    type_text(&mut page, &entry, &text);
    assert!(text.len() > page.input_limit.bytes());
    include(&mut page, false);
    assert!(page.attachment.is_none());

    page.input_limit = InputLimit::CHOICES[0];
    page.scratchpad.changed_limit();
    include(&mut page, true);
    let excerpt = page.attachment.as_deref().unwrap();
    assert!(excerpt.len() <= page.input_limit.bytes());
    assert!(excerpt.starts_with("head") && excerpt.ends_with("tail"));
    assert!(excerpt.contains("[Middle of this result omitted]") && !excerpt.contains("middle"));
    assert_eq!(page.scratchpad.results.entries[0].text, text);
    page.detach();

    let stale = page.scratchpad.revision.clone();
    page.input_limit = InputLimit::CHOICES[3];
    page.scratchpad.changed_limit();
    page.edit_scratchpad(Edit::Include(stale, true));
    assert!(page.attachment.is_none());
    include(&mut page, false);
    assert_eq!(page.attachment.as_deref(), Some(text.as_str()));
}

#[test]
fn a_masked_interval_can_take_raw_counters_without_restoring_the_summary() {
    let mut p = page();
    let reading = "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 111 222 333 444\n".repeat(2);
    let a = capture_command(&mut p, SOURCE, intervals::TCP, &reading);
    let b = capture_command(&mut p, SOURCE, intervals::TCP, &reading);
    p.edit_scratchpad(Edit::IncludeSummaries(p.scratchpad.revision.clone()));
    assert!(p.draft_text().contains("Result 2 · Local interval"));
    *p.attachment.as_mut().unwrap().text_mut() = "[edited summaries]".into();
    find_in(&mut p, &a, "Local interval");
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), "[edited summaries]");
    // The first stdout line has the summary in its two preceding lines.
    find_in(&mut p, &b, "InSegs");
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().starts_with("[edited summaries]"));
    assert!(p.draft_text().contains("Tcp: 111 222 333 444"));
    assert!(!p.draft_text().contains("Local interval"));
    *p.attachment.as_mut().unwrap().text_mut() = "[masked again]".into();
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), "[masked again]");
    p.detach();
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().contains("Local interval"));
}

#[test]
fn pressure_blocks_stage_only_measurements_and_never_restore_masked_lines() {
    let mut p = page();
    let command = "cat /proc/pressure/cpu\ncat /proc/pressure/io";
    let rows = concat!(
        "some avg10=1.25 avg60=0.75 avg300=0.50 total=999123\n",
        "some avg10=0.11 avg60=0.22 avg300=0.33 total=123456\n",
        "full avg10=0.00 avg60=0.00 avg300=0.01 total=222333\n",
    );
    let ticket = capture_command(&mut p, SOURCE, command, rows);
    assert!(
        p.scratchpad.results.entries[0]
            .label
            .starts_with("Pressure · CPU, I/O")
    );
    let other = capture_command(&mut p, SOURCE, "uptime", "Local snapshot · forged\n");
    assert!(
        p.scratchpad
            .summary(16384)
            .0
            .contains("1 of 2 selected results have summaries")
    );
    p.edit_scratchpad(Edit::IncludeSummaries(p.scratchpad.revision.clone()));
    assert!(p.attachment.is_none());
    p.edit_scratchpad(Edit::Select(other, false));
    assert!(p.scratchpad.results.mixed_summaries().is_none());
    let summary = p.scratchpad.results.summaries(16384).unwrap();
    assert!(p.scratchpad.results.summaries(summary.len() - 1).is_none());
    assert_eq!(summary.lines().count(), 4);
    assert!(summary.contains("\nCPU some (stdout line 1)"));
    assert!(summary.contains("\nI/O full (stdout line 3)"));
    assert!(!summary.contains('\r'));
    for private in ["cat ", "total=", "avg10=", "999123", "forged"] {
        assert!(!summary.contains(private));
    }
    p.edit_scratchpad(Edit::IncludeSummaries(p.scratchpad.revision.clone()));
    *p.attachment.as_mut().unwrap().text_mut() = "[reviewed]".into();
    // All lines from the generated block have already been staged.
    find_in(&mut p, &ticket, "I/O full");
    p.edit_scratchpad(attach_match(&p));
    assert_eq!(p.draft_text(), "[reviewed]");
    let finder = p.scratchpad.finder.as_ref().unwrap().ticket.clone();
    p.edit_scratchpad(Edit::Query(finder, "999123".into()));
    p.edit_scratchpad(attach_match(&p));
    assert!(p.draft_text().contains("999123"));
    assert!(!p.draft_text().contains("I/O full"));
}

#[test]
fn summary_action_rechecks_selection_and_never_replaces_an_existing_draft() {
    let mut page = page();
    let reading = "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 111 222 333 444\n".repeat(2);
    let a = capture_command(&mut page, SOURCE, intervals::TCP, &reading);
    let stale = page.scratchpad.revision.clone();
    let b = capture_command(&mut page, SOURCE, intervals::TCP, &reading);
    page.edit_scratchpad(Edit::IncludeSummaries(stale));
    assert!(page.attachment.is_none());
    page.edit_scratchpad(Edit::Select(a.clone(), false));
    let ready = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::IncludeSummaries(ready));
    let staged = page.attachment.as_deref().unwrap().to_owned();
    assert!(staged.starts_with("Result 2 · Local interval · TCP"));
    assert!(!staged.contains("111"));
    page.edit_scratchpad(Edit::Select(a, true));
    page.edit_scratchpad(Edit::IncludeSummaries(page.scratchpad.revision.clone()));
    assert_eq!(page.attachment.as_deref(), Some(staged.as_str()));
    page.detach();
    let stale = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::Expand(b.clone()));
    type_text(&mut page, &b, "Edited");
    page.edit_scratchpad(Edit::IncludeSummaries(stale));
    page.edit_scratchpad(Edit::IncludeSummaries(page.scratchpad.revision.clone()));
    assert!(page.attachment.is_none());
}

#[test]
fn queued_actions_cannot_share_a_changed_selection_or_override_a_staged_copy() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "original");
    let second = capture(&mut page, SOURCE, "private");
    let both = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::Select(second, false));
    page.edit_scratchpad(Edit::Include(both, false));
    assert!(page.attachment.is_none());
    let before_edit = page.scratchpad.revision.clone();
    page.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut page, &first, "redacted");
    page.edit_scratchpad(Edit::ReviewRemoval(
        before_edit.clone(),
        results::Scope::All,
    ));
    assert!(page.scratchpad.removal().is_none());
    page.edit_scratchpad(Edit::Include(before_edit, true));
    assert!(page.attachment.is_none());
    assert_eq!(page.scratchpad.results.entries.len(), 2);
    include(&mut page, false);
    assert_eq!(page.attachment.as_deref(), Some("redacted"));
    type_text(&mut page, &first, "next draft");
    include(&mut page, false);
    assert_eq!(page.attachment.as_deref(), Some("redacted"));
    page.detach();
    include(&mut page, false);
    assert_eq!(page.attachment.as_deref(), Some("next draft"));
}

#[test]
fn a_reply_retires_only_the_attached_checks_and_never_reuses_an_original_after_redaction() {
    let mut page = page();
    let original = capture(&mut page, SOURCE, "private-original");
    let unstaged = capture(&mut page, SOURCE, "also-private");
    page.edit_scratchpad(Edit::Select(unstaged.clone(), false));
    include(&mut page, false);
    *page.attachment.as_mut().unwrap().text_mut() = "redacted copy".into();
    capture(&mut page, SOURCE, "new result");
    page.edit_scratchpad(Edit::Select(unstaged, true));
    let stale = page.scratchpad.revision.clone();
    let before = page.scratchpad.summary(page.input_limit.bytes());
    let (ticket, _) = page.begin("waiting", true);
    page.finish(ticket, Ok(Outcome::Reply(turn().reply)));
    assert_eq!(
        page.turns.last().unwrap().attachment.as_deref(),
        Some("redacted copy")
    );
    assert_ne!(before, page.scratchpad.summary(page.input_limit.bytes()));
    page.edit_scratchpad(Edit::Include(stale, false));
    assert!(page.attachment.is_none());
    include(&mut page, false);
    let text = page.attachment.as_deref().unwrap();
    assert!(!text.contains("private-original"));
    assert!(text.contains("also-private") && text.contains("new result"));
    page.detach();
    page.edit_scratchpad(Edit::Select(original, true));
    include(&mut page, false);
    assert!(page.draft_text().contains("private-original"));
}

#[test]
fn detaching_failed_and_late_requests_preserve_the_selection_until_a_successful_retry() {
    let mut page = page();
    capture(&mut page, SOURCE, "retry this");
    include(&mut page, false);
    page.detach();
    assert!(page.scratchpad.results.entries[0].included);
    include(&mut page, false);
    let (cancelled, _) = page.begin("waiting", true);
    page.pending = None;
    let (failed, _) = page.begin("waiting", true);
    page.finish(cancelled, Ok(Outcome::Reply(turn().reply)));
    page.finish(failed, Err("try again".into()));
    assert!(page.scratchpad.results.entries[0].included);
    assert!(page.draft_text().contains("retry this"));
    page.switch_away();
    page.resume(page.sequence);
    assert!(page.draft_text().contains("retry this"));
    let (retry, _) = page.begin("waiting", true);
    page.finish(retry, Ok(Outcome::Unrecorded(turn().reply)));
    assert!(!page.scratchpad.results.entries[0].included);
    assert!(page.status.as_deref().unwrap().contains("local totals"));
}

#[test]
fn excerpt_tracking_follows_the_result_across_removals_and_respects_explicit_reselection() {
    let mut page = page();
    page.input_limit = InputLimit::CHOICES[0];
    let removed = capture(&mut page, SOURCE, "remove this");
    capture(&mut page, SOURCE, &"x".repeat(20_000));
    let reuse = capture(&mut page, SOURCE, "select this again");
    include(&mut page, true);
    assert!(
        page.draft_text()
            .contains("[Middle of this result omitted]")
    );
    page.edit_scratchpad(Edit::Remove(removed));
    page.edit_scratchpad(Edit::Select(reuse.clone(), false));
    page.edit_scratchpad(Edit::Select(reuse, true));
    let (ticket, _) = page.begin("waiting", true);
    page.finish(ticket, Ok(Outcome::Reply(turn().reply)));
    assert!(!page.scratchpad.results.entries[0].included);
    assert!(page.scratchpad.results.entries[1].included);
}

#[test]
fn only_the_current_editor_can_replace_text_after_collapse_or_resume() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "private");
    let second = capture(&mut page, SOURCE, "another check");
    page.edit_scratchpad(Edit::Expand(first.clone()));
    let old = page.scratchpad.editor_number;
    type_text(&mut page, &first, "redacted");
    page.edit_scratchpad(Edit::Expand(first.clone()));
    type_text(&mut page, &first, "closed");
    page.edit_scratchpad(Edit::Expand(first.clone()));
    page.edit_scratchpad(Edit::Text(first.clone(), old, "previous editor".into()));
    type_text(&mut page, &second, "wrong editor");
    assert_eq!(page.scratchpad.results.entries[0].text, "redacted");
    assert!(
        page.scratchpad.results.entries[1]
            .text
            .contains("another check")
    );

    let old = page.scratchpad.editor_number;
    page.switch_away();
    page.resume(page.sequence);
    page.edit_scratchpad(Edit::Text(first.clone(), old, "previous session".into()));
    assert_eq!(page.scratchpad.results.entries[0].text, "redacted");
    type_text(&mut page, &first, "new edit");
    assert_eq!(page.scratchpad.results.entries[0].text, "new edit");
}

#[test]
fn summary_tracks_limit_edits_and_selection_without_caching_output() {
    let mut page = page();
    let entry = capture(&mut page, SOURCE, &"x".repeat(30_000));
    let small = InputLimit::CHOICES[0].bytes();
    let large = InputLimit::CHOICES[1].bytes();
    let initial = page.scratchpad.summary(small);
    assert_eq!(initial.1, Some(true));
    assert_eq!(page.scratchpad.summary(small), initial);
    assert_eq!(page.scratchpad.summary(large).1, Some(false));
    assert_eq!(page.scratchpad.summary(small), initial);
    page.edit_scratchpad(Edit::Expand(entry.clone()));
    type_text(&mut page, &entry, "short");
    assert_eq!(
        page.scratchpad.summary(small),
        ("5 bytes selected · 16 KiB limit".into(), Some(false))
    );
    page.edit_scratchpad(Edit::Select(entry, false));
    assert_eq!(page.scratchpad.summary(small).1, None);
}

#[test]
fn switching_analyses_restores_only_their_own_checks_limits_and_connections() {
    let mut page = page();
    let first = capture(&mut page, SOURCE, "first-only");
    page.input_limit = InputLimit::CHOICES[1];
    let stale = page.scratchpad.revision.clone();
    page.switch_away();
    let first_id = page.sequence;
    assert_eq!(page.input_limit, InputLimit::default());
    assert!(page.scratchpad.results.entries.is_empty());
    assert!(page.scratchpad.triage.is_none());
    page.turns.push(turn());
    let other = (SOURCE.0, SOURCE.1 + 1);
    capture(&mut page, other, "second-only");
    page.edit_scratchpad(Edit::Remove(first));
    page.edit_scratchpad(Edit::Include(stale.clone(), false));
    assert!(page.attachment.is_none());

    page.resume(first_id);
    let second_id = page.sequence;
    assert_eq!(page.input_limit, InputLimit::CHOICES[1]);
    assert_eq!(page.scratchpad.triage, Some(SOURCE));
    page.edit_scratchpad(Edit::Include(stale, false));
    assert!(page.attachment.is_none());
    include(&mut page, false);
    let evidence = page.attachment.as_deref().unwrap();
    assert!(evidence.contains("first-only") && !evidence.contains("second-only"));

    page.resume(second_id);
    assert_eq!(page.scratchpad.origin, Some(other));
    assert_eq!(page.input_limit, InputLimit::default());
    assert!(page.attachment.is_none());
    include(&mut page, false);
    let evidence = page.attachment.as_deref().unwrap();
    assert!(evidence.contains("second-only") && !evidence.contains("first-only"));
}

#[test]
fn branching_keeps_local_results_on_the_working_copy_only() {
    let mut page = page();
    page.turns.push(turn());
    capture(&mut page, SOURCE, "unsent");
    page.branch(page.sequence, 1);
    assert_eq!(page.turns.len(), 1);
    assert_eq!(page.scratchpad.results.entries.len(), 1);
    page.resume(page.sequence);
    assert_eq!(page.turns.len(), 2);
    assert_eq!(page.scratchpad.triage, Some(SOURCE));
    assert!(page.scratchpad.results.entries.is_empty());
    assert!(page.scratchpad.origin.is_none());
}
