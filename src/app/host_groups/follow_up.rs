//! Validate the exact recipients of an unsent follow-up against the current SSH sessions.
use super::*;
use std::collections::BTreeMap;

impl TerminalApp {
    pub(super) fn follow_up_logins(
        &self,
        tab: TabId,
        panes: &BTreeSet<u64>,
    ) -> Option<BTreeMap<u64, u64>> {
        if self.tabs.active_id() != Some(tab) || self.picker.is_some() || self.switcher.is_some() {
            return None;
        }
        Some(
            self.tabs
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
                .collect(),
        )
    }
}

impl HostGroup {
    pub(super) fn visible_addresses<'a>(&self, roster: &'a [Target]) -> BTreeMap<u64, &'a str> {
        self.shown(roster)
            .map(|target| (target.pane, target.names.address()))
            .collect()
    }

    // Check every original address and login, including hosts that are now
    // hidden by the roster filter. Never silently shrink a reviewed set.
    pub(super) fn follow_up_matches(
        &self,
        run: &Submission,
        panes: &BTreeSet<u64>,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
        allow_running: bool,
    ) -> bool {
        if roster.iter().any(|target| {
            panes.contains(&target.pane)
                && (!target.connected
                    || matches!(
                        target.state,
                        TargetState::HostKey(_) | TargetState::Authentication(_)
                    ))
        }) {
            return false;
        }
        let visible = self.visible_addresses(roster);
        let verified: BTreeSet<_> = run
            .results
            .iter()
            .filter_map(|item| {
                let pane = item.target.pane;
                if !panes.contains(&pane)
                    || visible.get(&pane) != Some(&item.target.names.address())
                {
                    return None;
                }
                let generation = match item.execution()? {
                    GroupExecution::Finished(result) => result.link.generation,
                    GroupExecution::Running { target, .. } if allow_running => target.generation,
                    _ => return None,
                };
                (generations.get(&pane) == Some(&generation)).then_some(pane)
            })
            .collect();
        !panes.is_empty() && &verified == panes
    }
}
