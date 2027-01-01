//! Draft a command for the exact matching recipients of a live or paused search.
use super::*;

impl State {
    fn matching_panes(&self, shown: &[ShownLine<'_>]) -> BTreeSet<u64> {
        if !matches!(self.filter.search.matcher, Some(Ok(_))) {
            return BTreeSet::new();
        }
        shown
            .iter()
            .filter(|row| row.matched)
            .map(|row| row.line.pane)
            .collect()
    }

    pub(super) fn follow_up_button(
        &self,
        tab: TabId,
        submission: &Submission,
        shown: &[ShownLine<'_>],
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if submission.content.command().is_none() {
            return View::empty();
        }
        let panes = self.matching_panes(shown);
        if panes.is_empty() {
            return View::empty();
        }
        let count = panes.len();
        let run = submission.id;
        Button::new()
            .automation_name("Prepare follow-up for matching hosts")
            .on_click(ctx.callback(move |_| {
                Message::HostGroup(super::super::Action::LiveOutput(
                    tab,
                    run,
                    Action::PrepareMatching(panes.clone()),
                ))
            }))
            .content(format!("Prepare follow-up ({count})"))
            .tooltip_with(title_tools::below(
                "Edit the command for matching hosts only. Nothing is sent.",
            ))
    }
}

impl TerminalApp {
    pub(in crate::app::host_groups) fn follow_up_matching_hosts(
        &mut self,
        tab: TabId,
        run: u64,
        panes: BTreeSet<u64>,
    ) {
        let roster = self.host_group_targets();
        let Some(generations) = self.follow_up_logins(tab, &panes) else {
            return;
        };
        if let Some(page) = self.host_group_mut(tab) {
            page.prepare_matching_draft(run, panes, &roster, &generations);
        }
    }
}

impl HostGroup {
    pub(in crate::app::host_groups) fn prepare_missing_draft(
        &mut self,
        run: u64,
        panes: BTreeSet<u64>,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
    ) -> bool {
        let Some(submission) = self.viewed_submission(run) else {
            return false;
        };
        let Some(check) = submission.transcript.output_expectation() else {
            return false;
        };
        if check.missing_panes() != panes || panes.is_empty() {
            return false;
        }
        if self.recorded_send.pending() {
            self.copy_feedback = "Finish the pending send before preparing a follow-up.".into();
            return false;
        }
        if !self.follow_up_matches(submission, &panes, roster, generations, false) {
            self.copy_feedback = "A host missing expected output is hidden or its original SSH login is unavailable. Check the roster before trying again.".into();
            return false;
        }
        self.copy_feedback.clear();
        self.load_scoped_draft(String::new(), panes);
        true
    }

    fn prepare_matching_draft(
        &mut self,
        run: u64,
        panes: BTreeSet<u64>,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
    ) {
        let Some(output) = self
            .live_output
            .as_ref()
            .filter(|state| state.submission == run)
        else {
            return;
        };
        let Some(submission) = self.viewed_submission(run) else {
            return;
        };
        // New lines may arrive between render and click. Re-evaluate the
        // displayed feed, including its frozen history when paused.
        let hosts = submission.output_hosts();
        let snapshot = output.snapshot(submission, &hosts);
        let current = output.matching_panes(&output.shown(&snapshot, &hosts));
        self.apply_matching_draft(run, panes, current, roster, generations);
    }

    fn apply_matching_draft(
        &mut self,
        run: u64,
        panes: BTreeSet<u64>,
        current: BTreeSet<u64>,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
    ) {
        let Some(submission) = self.viewed_submission(run) else {
            return;
        };
        let Some(command) = submission.content.command() else {
            return;
        };
        let error = if self.recorded_send.pending() {
            Some("Finish the pending send before preparing a follow-up.")
        } else if panes != current {
            Some("Matching hosts changed. Pause output and review the matches again.")
        } else if !self.follow_up_matches(submission, &panes, roster, generations, true) {
            Some(
                "A matching host is hidden or its original SSH session is unavailable. Review the roster or narrow the search.",
            )
        } else {
            None
        };
        if let Some(error) = error {
            if let Some(output) = &mut self.live_output {
                output.copy_feedback = Some(error.into());
            }
            return;
        }
        self.load_scoped_draft(command.to_owned(), panes);
        self.live_output = None;
        self.focus_loaded_command = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::events::GroupCommandResult;

    fn setup() -> (HostGroup, Vec<Target>, BTreeMap<u64, u64>) {
        let mut page = HostGroup {
            draft: "keep me".into(),
            selected: BTreeSet::from([2]),
            ..Default::default()
        };
        let running = GroupExecution::Running {
            target: GroupInterruptTarget {
                generation: 3,
                serial: 7,
            },
            started_at: Instant::now(),
        };
        let finished = GroupExecution::Finished(Arc::new(GroupCommandResult {
            link: CommandLink {
                generation: 8,
                id: 9,
            },
            exit_code: Some(1),
            duration: Duration::ZERO,
            output: GroupOutput::Unavailable("Expired"),
        }));
        let deliveries: Vec<_> = [(1, "East", running), (2, "West", finished)]
            .into_iter()
            .map(|(pane, name, execution)| Delivery {
                target: Target {
                    pane,
                    name: name.into(),
                    names: filter::Names::new(name, "same.test", "ops", 22),
                    profile: None,
                    connected: true,
                    state: TargetState::InUse,
                },
                status: DeliveryStatus::Sent,
                execution: Some(watch::channel(execution).1),
                interrupt: None,
            })
            .collect();
        let roster = deliveries.iter().map(|item| item.target.clone()).collect();
        page.submit(
            SubmissionContent::Command("show  status".into()),
            deliveries,
            GroupTranscript::default(),
        );
        page.update_live_output(1, Action::Open);
        page.update_live_output(1, Action::Search("warning".into()));
        (page, roster, BTreeMap::from([(1, 3), (2, 8)]))
    }

    #[test]
    fn matches_require_a_valid_search_and_exclude_context_and_duplicates() {
        let (mut page, _, _) = setup();
        let line = |pane| GroupTranscriptLine {
            id: pane,
            pane,
            elapsed_ms: 0,
            text: if pane == 1 { "warning" } else { "nearby" }.into(),
            shortened: false,
        };
        let (east, west) = (line(1), line(2));
        let row = |matched| ShownLine {
            line: if matched { &east } else { &west },
            matched,
            name: "host",
        };
        let shown = [row(true), row(false), row(true)];
        let matches = |page: &HostGroup| page.live_output.as_ref().unwrap().matching_panes(&shown);
        assert_eq!(matches(&page), BTreeSet::from([1]));
        page.update_live_output(1, Action::ClearFilters);
        assert!(matches(&page).is_empty());
        page.update_live_output(1, Action::UseRegex(true));
        page.update_live_output(1, Action::Search("(".into()));
        assert!(matches(&page).is_empty());
    }

    #[test]
    fn stale_match_is_rejected_and_a_verified_mixed_run_can_be_restored() {
        let (mut page, roster, generations) = setup();
        let both = BTreeSet::from([1, 2]);
        // This run has no retained lines. A stale button cannot supply its own matches.
        page.update_live_output(1, Action::Pause);
        page.prepare_matching_draft(1, both.clone(), &roster, &generations);
        assert!(page.live_output.as_ref().unwrap().copy_feedback.is_some());
        assert!(page.previous_draft.is_none());
        assert_eq!(page.draft, "keep me");

        // Apply a revalidated set containing one running and one completed command.
        page.apply_matching_draft(1, both.clone(), both.clone(), &roster, &generations);
        assert!(page.live_output.is_none() && page.focus_loaded_command);
        assert_eq!(page.selected, both);
        assert_eq!(page.draft, "show  status");
        assert_eq!(page.submissions.len(), 1);
        assert!(page.restore_draft());
        assert_eq!(page.draft, "keep me");
        assert_eq!(page.selected, BTreeSet::from([2]));
    }

    #[test]
    fn missing_confirmation_requires_a_finished_command_and_visible_original_login() {
        let (mut page, roster, generations) = setup();
        page.live_output = None;
        let missing = BTreeSet::from([2]);
        let eligible = |page: &HostGroup, panes: &BTreeSet<u64>, logins: &BTreeMap<u64, u64>| {
            page.follow_up_matches(&page.submissions[0], panes, &roster, logins, false)
        };
        assert!(eligible(&page, &missing, &generations));
        assert!(!eligible(&page, &BTreeSet::from([1, 2]), &generations));
        assert!(!eligible(&page, &missing, &BTreeMap::from([(2, 9)])));
        page.filter.set_query("East".into());
        assert!(!eligible(&page, &missing, &generations));
        page.filter.clear();
        // No expectation was armed. Even a valid pane from an old button must be ignored.
        assert!(!page.prepare_missing_draft(1, missing, &roster, &generations));
        assert_eq!(page.draft, "keep me");
        assert!(page.previous_draft.is_none());
    }

    #[test]
    fn matching_follow_up_never_drops_or_substitutes_a_recipient() {
        let (mut page, roster, generations) = setup();
        let reject = |page: &mut HostGroup, roster: &[Target], generations: &BTreeMap<u64, u64>| {
            let both = BTreeSet::from([1, 2]);
            page.apply_matching_draft(1, both.clone(), both, roster, generations);
            let output = page.live_output.as_mut().unwrap();
            assert!(output.copy_feedback.take().is_some());
            assert!(page.previous_draft.is_none() && !page.focus_loaded_command);
            assert_eq!(page.draft, "keep me");
            assert_eq!(page.selected, BTreeSet::from([2]));
        };
        page.filter.set_query("East".into());
        reject(&mut page, &roster, &generations);
        page.filter.clear();
        reject(&mut page, &roster, &BTreeMap::from([(1, 4), (2, 8)]));
        reject(&mut page, &roster, &BTreeMap::from([(1, 3)]));
        let mut changed = roster.clone();
        changed[1].connected = false;
        reject(&mut page, &changed, &generations);
        changed[1].connected = true;
        changed[1].state = TargetState::Authentication(None);
        reject(&mut page, &changed, &generations);
        changed[1].state = TargetState::InUse;
        changed[1].names = filter::Names::new("West", "other.test", "ops", 22);
        reject(&mut page, &changed, &generations);
        page.submissions[0].results[1].execution =
            Some(watch::channel(GroupExecution::AwaitingMarkers).1);
        reject(&mut page, &roster, &generations);
    }
}
