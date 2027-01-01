use super::*;

impl PageState {
    fn filtered_panes(&self) -> Option<BTreeSet<u64>> {
        let report = self.report.as_ref()?;
        if self.reading.is_some() || report.verify.pending() || report.show == Show::All {
            return None;
        }
        let panes: BTreeSet<_> = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(index, _)| report.visible(*index))
            .map(|(_, host)| host.pane)
            .collect();
        (!panes.is_empty() && panes.len() < self.hosts.len()).then_some(panes)
    }

    pub(super) fn follow_up(
        &self,
        send: impl Fn(Action) -> Message + Copy + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(panes) = self.filtered_panes() else {
            return View::empty();
        };
        let count = panes.len();
        let label = if count == 1 {
            "Select only this host".into()
        } else {
            format!("Select only these {count} hosts")
        };
        Button::new()
            .style(ButtonStyle::Subtle)
            .on_click(ctx.callback(move |_| send(Action::UseHosts(panes.clone()))))
            .content(label)
    }

    fn validate_selection(
        &self,
        offered: &BTreeSet<u64>,
        checked: &BTreeSet<u64>,
        generation: impl Fn(u64) -> Option<u64>,
    ) -> Result<(), &'static str> {
        if self.filtered_panes().as_ref() != Some(offered) {
            return Err("The file results changed. Review the filtered hosts again.");
        }
        if !offered.is_subset(checked) {
            return Err("A filtered host is no longer checked and shown. Review the roster again.");
        }
        for host in self
            .hosts
            .iter()
            .filter(|host| offered.contains(&host.pane))
        {
            if host.generation.is_none() || generation(host.pane) != host.generation {
                return Err(
                    "A filtered SSH connection changed or is unavailable. The roster selection was kept.",
                );
            }
        }
        Ok(())
    }
}

impl TerminalApp {
    pub(super) fn use_file_result_hosts(&mut self, id: TabId, offered: BTreeSet<u64>) {
        // The caller checked the active tab and comparison revision. Validate the
        // exact displayed set again before changing any roster or draft state.
        let roster = self.host_group_targets();
        let Some(Page::HostGroup(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        let Some(Current::Compare(view)) = &page.transfer.view else {
            return;
        };
        let result = if page.recorded_send.pending() {
            Err("Finish the pending send before changing the roster selection.")
        } else {
            view.validate_selection(&offered, &page.selected_shown(&roster), |pane| {
                self.group_transfer_connection(pane, Direction::Download)
                    .map(|(_, generation)| generation)
            })
        };
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        if let Err(error) = result {
            if let Some(Current::Compare(view)) = &mut page.transfer.view {
                view.notice = Some(error.into());
            }
            return;
        }
        page.load_scoped_draft(page.draft.clone(), offered);
        page.transfer.view = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> PageState {
        let mut report = Report::from_reads(vec![
            Ok("a".into()),
            Ok("b".into()),
            Ok("b".into()),
            Err("missing".into()),
        ]);
        report.show = Show::Different;
        PageState {
            hosts: (1..=4)
                .map(|pane| Offer {
                    pane,
                    name: format!("Host {pane}"),
                    address: format!("user@host{pane}:22"),
                    generation: Some(pane * 10),
                })
                .collect(),
            mode: Mode::Text,
            path: "/etc/hosts".into(),
            report: Some(report),
            reading: None,
            notice: None,
        }
    }

    #[test]
    fn reveal_uses_only_readable_visible_rows_on_the_original_login() {
        let mut view = example();
        assert_eq!(
            view.reveal_target(1),
            Some((2, 20, "/etc".into(), "hosts".into()))
        );
        assert!(view.reveal_target(0).is_none()); // reference hidden by Different
        assert!(view.reveal_target(usize::MAX).is_none());
        view.report.as_mut().unwrap().show = Show::All;
        assert!(view.reveal_target(3).is_none()); // failed read
        view.path = "/name with spaces".into();
        assert_eq!(
            view.reveal_target(0),
            Some((1, 10, "/".into(), "name with spaces".into()))
        );
        view.path = "/tmp/../hosts".into();
        assert!(view.reveal_target(1).is_none());
        view.path = "/etc/hosts".into();
        view.hosts[1].generation = None;
        assert!(view.reveal_target(1).is_none());
        view.reading = Some(Reading {
            _guard: InFlight(TransferCancel::default()),
            pair: None,
        });
        assert!(view.reveal_target(0).is_none());
    }

    #[test]
    fn follow_up_requires_the_exact_filtered_set_and_every_reviewed_connection() {
        let mut view = example();
        let offered = view.filtered_panes().unwrap();
        assert_eq!(offered, BTreeSet::from([2, 3]));
        let checked = BTreeSet::from([1, 2, 3, 4]);
        let current = |pane| Some(pane * 10);
        assert!(view.validate_selection(&offered, &checked, current).is_ok());
        assert!(
            view.validate_selection(&offered, &BTreeSet::from([2]), current)
                .is_err()
        );
        assert!(
            view.validate_selection(&offered, &checked, |pane| if pane == 3 {
                Some(31)
            } else {
                current(pane)
            })
            .is_err()
        );
        view.report.as_mut().unwrap().select(0, 1);
        assert!(
            view.validate_selection(&offered, &checked, current)
                .is_err()
        );
        assert_eq!(view.filtered_panes().unwrap(), BTreeSet::from([1]));
    }

    #[test]
    fn no_follow_up_for_an_unfiltered_or_empty_report_or_an_active_refresh() {
        let mut view = example();
        view.report.as_mut().unwrap().show = Show::All;
        assert_eq!(view.filtered_panes(), None);
        view.report.as_mut().unwrap().show = Show::Unavailable;
        view.hosts[3].generation = None;
        let offered = view.filtered_panes().unwrap();
        assert!(
            view.validate_selection(&offered, &offered, |_| None)
                .is_err()
        );
        view.reading = Some(Reading {
            _guard: InFlight(TransferCancel::default()),
            pair: None,
        });
        assert_eq!(view.filtered_panes(), None);
        view.reading = None;
        view.report.as_mut().unwrap().show = Show::Changes;
        assert_eq!(view.filtered_panes(), None);
    }
}
