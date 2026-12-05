use super::*;
use std::time::{Duration, Instant};

const CONNECTION_WAIT: Duration =
    Duration::from_secs(group::watch::DEFAULT_CONNECTION_WAIT_SECONDS);

pub(super) struct WatchGroup {
    pub id: TabId,
    pub panes: Vec<LaunchedGroupPane>,
    pub roster: BTreeMap<u64, String>,
}

pub(super) enum Launch {
    Waiting(Waiting),
    Failed(String),
}

pub(super) struct Waiting {
    archive: RepeatPlan,
    roster: BTreeMap<u64, String>,
    deadline: Instant,
}

impl Waiting {
    fn ready(
        &self,
        plan: Result<group::SnapshotPlan, String>,
        now: Instant,
    ) -> Option<Result<(group::SnapshotPlan, String), String>> {
        let changed = "The SSH group selection changed before the archived watch could start.";
        let Ok(plan) = plan else {
            return Some(Err(changed.into()));
        };
        if plan.hosts.len() != self.roster.len()
            || plan
                .hosts
                .iter()
                .any(|host| self.roster.get(&host.pane_id) != Some(&host.endpoint))
        {
            return Some(Err(changed.into()));
        }
        if now >= self.deadline {
            return Some(Err(
                "The archived Health watch timed out waiting for SSH connections.".into(),
            ));
        }
        if plan.hosts.iter().any(|host| host.source.is_err()) {
            return None;
        }
        let token = plan.roster_token().map_err(|error| format!("{error:#}"));
        Some(token.map(|token| (plan, token)))
    }
}

impl State {
    pub(super) fn watch_waiting(&self) -> bool {
        matches!(self.queued_watch, Some(Launch::Waiting(_)))
    }

    pub(in crate::app::host_groups) fn queued_watch_view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (status, button) = match &self.queued_watch {
            None => return View::empty(),
            Some(Launch::Waiting(_)) => (
                "Waiting for SSH connections before starting the archived Health watch.",
                "Cancel queued watch",
            ),
            Some(Launch::Failed(error)) => (error.as_str(), "Dismiss watch status"),
        };
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(status)
                .text_wrapping(TextWrapping::Wrap),
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(id, Action::DismissQueuedWatch)))
                .content(button),
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_group_for_repeated_watch(
        &mut self,
        archive: RepeatPlan,
        members: Vec<(String, SshOptions)>,
        ctx: &ComponentContext<Self>,
    ) -> Result<()> {
        self.check_saved_group_launch()?;
        let WatchGroup { id, roster, .. } =
            self.install_watch_group(archive.baseline.group_name(), &archive.roster, members)?;
        self.host_group_by_id_mut(id)
            .expect("the watch launch created an SSH group")
            .health_check
            .queued_watch = Some(Launch::Waiting(Waiting {
            archive,
            roster,
            deadline: Instant::now() + CONNECTION_WAIT,
        }));
        self.tabs.select(id);
        self.close_health();
        self.sync_selection(ctx);
        self.activate(ctx);
        self.update_host_group_timer(ctx);
        Ok(())
    }

    pub(super) fn install_watch_group(
        &mut self,
        name: &str,
        required: &RolloutRoster,
        members: Vec<(String, SshOptions)>,
    ) -> Result<WatchGroup> {
        let addresses: Vec<_> = members
            .iter()
            .map(|(_, ssh)| address::display(&ssh.user, &ssh.host, ssh.port))
            .collect();
        let differences = required.address_differences(addresses.iter().map(String::as_str))?;
        anyhow::ensure!(
            differences.missing.is_empty() && differences.extra.is_empty(),
            "Choose one local SSH profile for each address in the archived watch."
        );
        let name = format!("{} watch", w11term::diagnostic_text::safe_text(name));
        let id = self.new_host_group_tab(Some(&name));
        let panes = self.install_host_group_panes(
            id,
            BTreeSet::new(),
            members.into_iter().map(|(name, ssh)| (Some(name), ssh)),
            PaneLaunch::Select,
            None,
        );
        let roster = panes
            .iter()
            .map(|pane| pane.pane_id)
            .zip(addresses)
            .collect();
        Ok(WatchGroup { id, panes, roster })
    }

    pub(super) fn poll_queued_health_watches(&mut self, ctx: &ComponentContext<Self>) {
        let now = Instant::now();
        let ready: Vec<_> = self.tabs.entries().iter().filter_map(|entry| {
            let Page::HostGroup(page) = &entry.value.page else {
                return None;
            };
            let Some(Launch::Waiting(waiting)) = &page.health_check.queued_watch else {
                return None;
            };
            let result = if page.health_check.check.is_some() || page.health_check.rollout_restore_pending() {
                Err("Another SSH Health operation was opened before the archived watch could start.".into())
            } else {
                waiting.ready(self.control_group_health_plan(entry.id), now)?
            };
            Some((entry.id, result))
        }).collect();
        for (id, result) in ready {
            let Some(group) = self.host_group_by_id_mut(id) else {
                continue;
            };
            let state = &mut group.health_check;
            let Some(Launch::Waiting(waiting)) = state.queued_watch.take() else {
                continue;
            };
            match result {
                Ok((snapshot, token)) => {
                    let revision =
                        state.install_repeat(waiting.archive, snapshot.label.clone(), token);
                    self.collect_group_health_watch_round(id, revision, Ok(snapshot), ctx);
                }
                Err(error) => state.queued_watch = Some(Launch::Failed(error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::group::{comparison::Limits, report::Host, watch::Schedule};

    #[test]
    fn queued_watch_waits_for_the_same_panes_until_its_deadline() {
        let now = Instant::now();
        let timestamp = Local::now().fixed_offset();
        let address = "ops@east:22";
        let baseline = Arc::new(report::Report::new(
            "Fleet",
            timestamp,
            timestamp,
            Order::Roster,
            vec![Host::new(7, "East", None, address, Err("No reading"))],
        ));
        let waiting = Waiting {
            archive: RepeatPlan {
                roster: Arc::new(baseline.rollout_roster().unwrap()),
                baseline,
                policy: NamedPolicy {
                    name: "Load".into(),
                    limits: Limits {
                        load_increase_thousandths: Some(125),
                        ..Limits::default()
                    },
                },
                schedule: Schedule::new(2, 1).unwrap(),
                timeout_seconds: 8,
            },
            roster: BTreeMap::from([(7, address.into())]),
            deadline: now + CONNECTION_WAIT,
        };
        let disconnected = |pane_id| {
            Ok(group::SnapshotPlan {
                label: "Fleet".into(),
                hosts: vec![group::SnapshotHost {
                    pane_id,
                    name: "East".into(),
                    profile: None,
                    endpoint: address.into(),
                    source: Err("SSH is disconnected".into()),
                }],
            })
        };
        assert!(waiting.ready(disconnected(7), now).is_none());
        let changed = waiting.ready(disconnected(8), now).unwrap().unwrap_err();
        assert!(changed.contains("selection changed"));
        let expired = waiting
            .ready(disconnected(7), waiting.deadline)
            .unwrap()
            .unwrap_err();
        assert!(expired.contains("timed out waiting"));
    }
}
