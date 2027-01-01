//! Prepare the existing draft for hosts that received every file in this upload.
use super::*;

impl Report {
    pub(super) fn fully_uploaded(&self, outcomes: &[Outcome]) -> Option<BTreeSet<u64>> {
        // start_host_group_transfer assigns a contiguous span to every reviewed
        // host, even when unavailable. Completion order never changes the slots.
        if self.direction != Direction::Upload
            || self.files_per_host == 0
            || self.files_per_host.checked_mul(self.offers.len())? != outcomes.len()
            || outcomes.iter().any(Outcome::pending)
        {
            return None;
        }
        let mut panes = BTreeSet::new();
        for (host, files) in self
            .offers
            .iter()
            .zip(outcomes.chunks_exact(self.files_per_host))
        {
            if files
                .iter()
                .all(|file| matches!(file, Outcome::Complete(_)))
            {
                panes.insert(host.pane);
            }
        }
        (!panes.is_empty() && panes.len() < self.offers.len()).then_some(panes)
    }

    fn validate_upload(
        &self,
        offered: &BTreeSet<u64>,
        checked: &BTreeSet<u64>,
        current: impl Fn(&Offer) -> Option<u64>,
    ) -> Result<(), &'static str> {
        if self.fully_uploaded(&self.batch.snapshot()).as_ref() != Some(offered) {
            return Err("The transfer results changed. Review the upload again.");
        }
        if !offered.is_subset(checked) {
            return Err("Some recipients are no longer checked and visible. Review the roster.");
        }
        for host in self
            .offers
            .iter()
            .filter(|host| offered.contains(&host.pane))
        {
            if host.generation.is_none() || host.generation != current(host) {
                return Err("An SSH login changed or is unavailable. The host selection was kept.");
            }
        }
        Ok(())
    }
}

impl TerminalApp {
    pub(super) fn select_uploaded_hosts(
        &mut self,
        id: TabId,
        revision: u64,
        offered: BTreeSet<u64>,
    ) {
        if self.tabs.active_id() != Some(id) || self.picker.is_some() || self.switcher.is_some() {
            return;
        }
        let roster = self.host_group_targets();
        let Some(Page::HostGroup(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        let Some(Current::Results(report)) = &page.transfer.view else {
            return;
        };
        if page.transfer.revision != revision {
            return;
        }
        let result = if page.recorded_send.pending() {
            Err("Finish the pending send before changing the roster selection.")
        } else {
            let visible = page.visible_addresses(&roster);
            report.validate_upload(&offered, &page.selected_shown(&roster), |host| {
                if visible.get(&host.pane).copied() != Some(host.address.as_str()) {
                    return None;
                }
                self.group_transfer_connection(host.pane, Direction::Upload)
                    .map(|(_, generation)| generation)
            })
        };
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        if let Err(error) = result {
            if let Some(Current::Results(report)) = &mut page.transfer.view {
                report.notice = Some(error);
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

    fn upload(files: Vec<Outcome>) -> Report {
        Report {
            direction: Direction::Upload,
            offers: [2, 7, 11]
                .into_iter()
                .map(|pane| Offer {
                    pane,
                    name: "server".into(),
                    address: "test@server:22".into(),
                    generation: Some(pane + 1),
                })
                .collect(),
            local: String::new(),
            remote: String::new(),
            files_per_host: 2,
            notice: None,
            rows: vec![],
            batch: Batch::new(files),
        }
    }

    #[test]
    fn upload_selection_counts_complete_hosts_only_after_every_result_settles() {
        let ok = Outcome::Complete(0);
        let mut report = upload(vec![]);
        let mut files = vec![ok.clone(); 6];
        assert!(report.fully_uploaded(&files).is_none());
        assert!(report.fully_uploaded(&files[..5]).is_none());
        for pending in [Outcome::Queued, Outcome::Active] {
            files[1] = pending;
            assert!(report.fully_uploaded(&files).is_none());
        }
        files[1] = Outcome::Failed("name exists".into());
        files[2] = Outcome::Cancelled {
            bytes: 1,
            partial: true,
        };
        assert_eq!(report.fully_uploaded(&files), Some(BTreeSet::from([11])));
        files[5] = Outcome::Unavailable("login changed");
        assert!(report.fully_uploaded(&files).is_none());
        report.files_per_host = 1;
        assert_eq!(
            report.fully_uploaded(&files[..3]),
            Some(BTreeSet::from([2]))
        );
        report.direction = Direction::Download;
        assert!(report.fully_uploaded(&files[..3]).is_none());
    }

    #[test]
    fn upload_selection_rechecks_the_whole_offered_set_and_each_original_login() {
        let mut files = vec![Outcome::Complete(10); 6];
        files[3] = Outcome::Failed("collision".into());
        let report = upload(files);
        let offered = BTreeSet::from([2, 11]);
        let checked = BTreeSet::from([2, 7, 11, 22]);
        let original = |host: &Offer| Some(host.pane + 1);
        assert_eq!(report.validate_upload(&offered, &checked, original), Ok(()));
        assert!(
            report
                .validate_upload(&BTreeSet::from([2]), &checked, original)
                .is_err()
        );
        assert!(
            report
                .validate_upload(&offered, &BTreeSet::from([2, 7]), original)
                .is_err()
        );
        for changed in [None, Some(99)] {
            assert!(
                report
                    .validate_upload(&offered, &checked, |host| if host.pane == 11 {
                        changed
                    } else {
                        original(host)
                    })
                    .is_err()
            );
        }
    }
}
