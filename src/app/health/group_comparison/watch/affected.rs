use super::{SnapshotPlan, Target, TerminalApp};
use std::collections::{BTreeMap, BTreeSet};
use windows_reactor::ComponentContext;

// Keep the sampled identities without keeping any SSH channels alive.
pub(super) struct Logins(BTreeMap<u64, (String, u64)>);

impl Logins {
    pub(super) fn capture(plan: &SnapshotPlan) -> Self {
        Self(
            plan.hosts
                .iter()
                .filter_map(|host| {
                    let login = host.source.as_ref().ok()?.connection_generation();
                    Some((host.pane_id, (host.endpoint.clone(), login)))
                })
                .collect(),
        )
    }

    pub(super) fn over_limits<'a>(mut self, addresses: impl Iterator<Item = &'a str>) -> Self {
        let mut requested: BTreeSet<_> = addresses.collect();
        self.0
            .retain(|_, (address, _)| requested.remove(address.as_str()));
        if !requested.is_empty() {
            self.0.clear();
        }
        self
    }

    pub(super) fn count(&self) -> usize {
        self.0.len()
    }

    fn checked(&self, current: &Self) -> Option<BTreeSet<u64>> {
        (!self.0.is_empty()
            && self
                .0
                .iter()
                .all(|(pane, login)| current.0.get(pane) == Some(login)))
        .then(|| self.0.keys().copied().collect())
    }
}

impl TerminalApp {
    pub(super) fn group_exceeded_hosts(
        &mut self,
        target: Target,
        watch_id: u64,
        index: usize,
        ctx: &ComponentContext<Self>,
    ) {
        let Target::Live(id, _) = target else { return };
        let current = self
            .control_group_health_plan(id)
            .ok()
            .map(|plan| Logins::capture(&plan));
        let Some(watch) = self
            .group_comparison_mut(&target, true)
            .and_then(|page| page.watch.as_mut())
            .filter(|watch| watch.open)
        else {
            return;
        };
        let Some((_, round)) = watch
            .run
            .as_ref()
            .filter(|run| run.id == watch_id)
            .and_then(|run| run.selected_round())
            .filter(|(selected, _)| *selected == index)
        else {
            return;
        };
        let Some(panes) = current.as_ref().and_then(|now| round.exceeded.checked(now)) else {
            watch.error = Some("An affected SSH pane disconnected, reconnected or left the selection. Run a fresh watch to group these hosts.".into());
            return;
        };
        watch.error = None;
        self.open_temporary_group("Over limits", panes, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logins() -> Logins {
        Logins(BTreeMap::from([
            (3, ("ops@east:22".into(), 1)),
            (7, ("ops@west:22".into(), 2)),
            (9, ("ops@east:23".into(), 3)),
        ]))
    }

    #[test]
    fn only_breaches_bind_to_the_original_panes_in_any_order() {
        let affected = logins().over_limits(["ops@east:23", "ops@west:22"].into_iter());
        let mut now = logins();
        now.0.remove(&3);
        assert_eq!(affected.checked(&now), Some(BTreeSet::from([7, 9])));
        assert!(
            logins()
                .over_limits(std::iter::empty())
                .checked(&now)
                .is_none()
        );
        assert!(
            logins()
                .over_limits(["ops@west:22", "missing"].into_iter())
                .checked(&now)
                .is_none()
        );
    }

    #[test]
    fn never_substitute_a_new_login_or_leave_out_a_missing_pane() {
        let affected = logins().over_limits(["ops@west:22", "ops@east:22"].into_iter());
        let mut now = logins();
        let login = now.0.remove(&7).unwrap();
        assert!(affected.checked(&now).is_none());
        now.0.insert(10, login.clone());
        assert!(affected.checked(&now).is_none());
        now.0.insert(7, (login.0, login.1 + 1));
        assert!(affected.checked(&now).is_none());
        now.0.insert(7, ("ops@east:22".into(), login.1));
        assert!(affected.checked(&now).is_none());
    }
}
