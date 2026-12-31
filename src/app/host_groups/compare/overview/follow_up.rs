//! Move from an exact run comparison to an unsent, reversible roster draft.
use super::*;

impl Open {
    fn changed(&self) -> BTreeSet<u64> {
        let ComparisonState::Ready(Ok(rows)) = &self.comparison else {
            return BTreeSet::new();
        };
        rows.iter()
            .filter(|row| {
                self.includes(row)
                    && matches!(
                        row.classification(self.ignore_timestamps),
                        Change::Output | Change::ExitCode | Change::OutputAndExit
                    )
            })
            .map(|row| row.pane)
            .collect()
    }

    pub(super) fn follow_up_button(
        &self,
        tab: TabId,
        current: &Submission,
        revision: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        const TITLE: &str = "Prepare follow-up for changed hosts";
        if current.content.command().is_none() {
            return View::empty();
        }
        let panes = self.changed();
        if panes.is_empty() {
            return View::empty();
        }
        let count = panes.len();
        let run = self.run;
        let tip = if count == 1 {
            "Edit the current command for 1 changed host. Nothing is sent.".to_owned()
        } else {
            format!("Edit the current command for {count} changed hosts. Nothing is sent.")
        };
        Button::new()
            .grid_column(1)
            .automation_name(TITLE)
            .on_click(ctx.callback(move |_| {
                message(
                    tab,
                    run,
                    Action::PrepareChanged {
                        revision,
                        panes: panes.clone(),
                    },
                )
            }))
            .content(format!("Prepare follow-up ({count})"))
            .tooltip_with(title_tools::below(tip))
    }
}

impl TerminalApp {
    pub(super) fn follow_up_changed_hosts(
        &mut self,
        tab: TabId,
        run: u64,
        revision: u64,
        panes: BTreeSet<u64>,
    ) {
        if self.tabs.active_id() != Some(tab) || self.picker.is_some() || self.switcher.is_some() {
            return;
        }
        let roster = self.host_group_targets();
        let generations: BTreeMap<_, _> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::Terminal(live) = &entry.value.page else {
                    return None;
                };
                let pane = live.session.pane_id;
                if !panes.contains(&pane)
                    || !live.session.is_direct_ssh_shell()
                    || live.device_busy
                    || live.browsing_sessions()
                    || live.session.prompts.current().is_some()
                {
                    return None;
                }
                let generation = live.session.ssh_connection_generation()?;
                (live.session.events.shell_generation() == Some(generation))
                    .then_some((pane, generation))
            })
            .collect();
        if let Some(page) = self.host_group_mut(tab) {
            page.prepare_changed_draft(run, revision, panes, &roster, &generations);
        }
    }
}

impl HostGroup {
    fn prepare_changed_draft(
        &mut self,
        run: u64,
        revision: u64,
        panes: BTreeSet<u64>,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
    ) {
        if self.comparison.revision != revision || panes.is_empty() {
            return;
        }
        let Some(open) = self.comparison.overview().filter(|open| open.run == run) else {
            return;
        };
        let Some(current) = self.viewed_submission(run) else {
            return;
        };
        let Some(command) = current.content.command() else {
            return;
        };
        // A filter edit need not replace the comparison. Rebuild its exact
        // membership, then verify every address and the *later* login.
        let error = if self.recorded_send.pending() {
            Some("Finish the pending send before preparing a follow-up.")
        } else if open.changed() != panes {
            Some("The comparison filters changed. Review the hosts again.")
        } else {
            let visible = self.visible_comparison_addresses(roster);
            let intended = current
                .results
                .iter()
                .filter(|item| panes.contains(&item.target.pane));
            let verified: BTreeSet<_> = intended
                .filter_map(|item| {
                    let (pane, address) = identity(item);
                    let GroupExecution::Finished(result) = item.execution()? else {
                        return None;
                    };
                    (visible.get(&pane) == Some(&address)
                        && generations.get(&pane) == Some(&result.link.generation))
                    .then_some(pane)
                })
                .collect();
            (verified != panes).then_some("A changed host is hidden, disconnected or on a different login. Review the roster or narrow the comparison.")
        };
        if let Some(error) = error {
            if let Some(open) = self.comparison.overview_mut(run, revision) {
                open.export_feedback = Some(error.into());
            }
            return;
        }
        self.load_scoped_draft(command.to_owned(), panes);
        self.comparison.overview = None;
        self.focus_loaded_command = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{capture, completed};
    use super::*;

    fn setup() -> (HostGroup, Vec<Target>) {
        let rows: Vec<_> = [
            Change::Output,
            Change::OutputAndExit,
            Change::ExitCode,
            Change::Unchanged,
            Change::CurrentOnly,
            Change::EarlierOnly,
            Change::Unavailable,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, change)| {
            let pane = i as u64 + 1;
            Row {
                pane,
                names: filter::Names::new(&format!("Host-{pane}"), "example.test", "ops", 22),
                change,
                without_timestamps: (pane == 1).then_some(Change::Unchanged),
                sides: None,
                detail: None,
            }
        })
        .collect();
        let mut page = HostGroup {
            draft: "unsent".into(),
            selected: BTreeSet::from([4]),
            ..Default::default()
        };
        for line in ["before", "new  command"] {
            page.submit(
                SubmissionContent::Command(line.into()),
                (1..=7)
                    .map(|n| completed(n, Some(0), capture("done", false)))
                    .collect(),
                GroupTranscript::default(),
            );
        }
        let roster = page
            .viewed_submission(2)
            .unwrap()
            .results
            .iter()
            .map(|item| item.target.clone())
            .collect();
        page.comparison.revision = 8;
        page.comparison.overview = Some(Box::new(Open {
            run: 2,
            baseline: Some(1),
            host_search: filter::Filter::default(),
            scope: Scope::All,
            ignore_timestamps: false,
            comparison: ComparisonState::Ready(Ok(rows)),
            export_feedback: None,
        }));
        (page, roster)
    }

    #[test]
    fn changed_follow_up_honors_search_classification_and_normalization() {
        let (mut page, roster) = setup();
        let open = page.comparison.overview_mut(2, 8).unwrap();
        assert_eq!(open.changed(), BTreeSet::from([1, 2, 3]));
        open.ignore_timestamps = true;
        assert_eq!(open.changed(), BTreeSet::from([2, 3]));
        open.scope = Scope::Only(Change::ExitCode);
        assert_eq!(open.changed(), BTreeSet::from([3]));
        open.scope = Scope::All;
        open.host_search.set_query("Host-2".into());
        assert_eq!(open.changed(), BTreeSet::from([2]));
        let generations = BTreeMap::from([(2, 3)]);
        page.prepare_changed_draft(2, 8, BTreeSet::from([2, 3]), &roster, &generations);
        assert_eq!(page.draft, "unsent");
        page.prepare_changed_draft(2, 8, BTreeSet::from([2]), &roster, &generations);
        assert_eq!(page.selected, BTreeSet::from([2]));
        assert_eq!(page.draft, "new  command");
        assert!(page.focus_loaded_command && !page.comparison.is_open());
        assert!(page.restore_draft());
        assert_eq!(page.draft, "unsent");
        assert_eq!(page.selected, BTreeSet::from([4]));
    }

    #[test]
    fn changed_follow_up_never_silently_drops_or_replaces_a_login() {
        let (mut page, mut roster) = setup();
        let panes = BTreeSet::from([1, 2, 3]);
        let mut generations = BTreeMap::from([(1, 3), (2, 3), (3, 3)]);
        page.prepare_changed_draft(2, 7, panes.clone(), &roster, &generations);
        generations.insert(3, 4);
        page.prepare_changed_draft(2, 8, panes.clone(), &roster, &generations);
        assert!(
            page.comparison
                .overview()
                .unwrap()
                .export_feedback
                .is_some()
        );
        generations.insert(3, 3);
        page.prepare_changed_draft(2, 8, panes.clone(), &roster[1..], &generations);
        roster[0].names = filter::Names::new("Host 1", "other.test", "ops", 22);
        page.prepare_changed_draft(2, 8, panes, &roster, &generations);
        assert!(page.comparison.is_open());
        assert_eq!(page.draft, "unsent");
        assert_eq!(page.selected, BTreeSet::from([4]));
        assert!(page.previous_draft.is_none());
    }
}
