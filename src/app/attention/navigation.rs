//! Traverse alert sources without visiting (or activating) a notification.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SourceId {
    Pane(u64),
    Group(TabId),
}

pub(super) fn source(target: NoticeTarget) -> SourceId {
    match target {
        NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
            SourceId::Pane(pane)
        }
        NoticeTarget::GroupRun { tab, .. }
        | NoticeTarget::GroupCanary { tab, .. }
        | NoticeTarget::GroupOutput { tab, .. }
        | NoticeTarget::GroupOutputMissing { tab, .. }
        | NoticeTarget::GroupLogins { tab, .. }
        | NoticeTarget::GroupHealthWatch { tab, .. } => SourceId::Group(tab),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusTarget {
    from: TabId,
    from_session: Option<u64>,
    to: TabId,
    source: SourceId,
}

#[derive(Default)]
pub(in crate::app) struct Destinations {
    next: Option<FocusTarget>,
    previous: Option<FocusTarget>,
}

impl Destinations {
    pub(in crate::app) fn get(&self, previous: bool) -> Option<FocusTarget> {
        if previous { self.previous } else { self.next }
    }
}

fn destinations(tabs: &Tabs<AppTab>, unread: Vec<NoticeTarget>) -> Destinations {
    let Some(from) = tabs.active_id().filter(|_| !unread.is_empty()) else {
        return Destinations::default();
    };
    let sources: BTreeSet<_> = unread.into_iter().map(source).collect();
    let from_session = tabs.active().and_then(AppTab::pane_id);
    // Follow strip and split order, including panes hidden by zoom.
    // The entry store is in creation order and can include moved panes.
    let mut order = Vec::new();
    for header in tabs.headers() {
        if let Some(layout) = tabs.group_layout(header.group_id()) {
            order.extend(layout.leaves());
        }
    }
    let Some(index) = order.iter().position(|&id| id == from) else {
        return Destinations::default();
    };
    let mut targets = order[index + 1..]
        .iter()
        .chain(&order[..index])
        .filter_map(|&to| {
            let tab = tabs.get(to)?;
            let source = match tab.page {
                Page::HostGroup(_) => SourceId::Group(to),
                _ => SourceId::Pane(tab.pane_id()?),
            };
            sources.contains(&source).then_some(FocusTarget {
                from,
                from_session,
                to,
                source,
            })
        });
    let next = targets.next();
    Destinations {
        next,
        previous: targets.next_back().or(next),
    }
}

impl TerminalApp {
    pub(in crate::app) fn unread_destinations(&self) -> Destinations {
        destinations(&self.tabs, self.inbox.unread_targets())
    }

    pub(in crate::app) fn focus_unread(
        &mut self,
        target: FocusTarget,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.select(target.to) {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal() -> AppTab {
        live_tab("SSH".into(), Source::Demo, false)
    }

    fn notice(tabs: &Tabs<AppTab>, id: TabId) -> NoticeTarget {
        NoticeTarget::Pane {
            pane: tabs.get(id).unwrap().pane_id().unwrap(),
            sequence: 1,
        }
    }

    #[test]
    fn follows_strip_and_layout_in_both_directions_even_when_zoomed() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(terminal());
        let other = tabs.insert(terminal());
        let right = tabs.split(left, terminal(), Axis::Columns).unwrap();
        let read = tabs.split(left, terminal(), Axis::Rows).unwrap();
        let unread = vec![
            notice(&tabs, other),
            notice(&tabs, left),
            notice(&tabs, right),
            notice(&tabs, right),
        ];
        assert_eq!(tabs.active_id(), Some(read));
        let targets = destinations(&tabs, unread.clone());
        assert_eq!(targets.next.unwrap().to, right);
        assert_eq!(targets.previous.unwrap().to, left);
        tabs.select(left);
        tabs.toggle_zoom();
        let targets = destinations(&tabs, unread.clone());
        assert_eq!(targets.next.unwrap().to, right);
        assert_eq!(targets.previous.unwrap().to, other);
        tabs.select(other);
        let targets = destinations(&tabs, unread);
        assert_eq!(targets.next.unwrap().to, left);
        assert_eq!(targets.previous.unwrap().to, right);
    }

    #[test]
    fn a_stale_alert_or_replaced_terminal_never_redirects_the_action() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(terminal());
        let second = tabs.insert(terminal());
        let alert = notice(&tabs, first);
        let current = notice(&tabs, second);
        let targets = destinations(&tabs, vec![current, alert]);
        assert_eq!(targets.next.unwrap().to, first);
        assert_eq!(targets.previous, targets.next);
        assert!(destinations(&tabs, vec![current]).next.is_none());
        *tabs.get_mut(first).unwrap() = terminal();
        assert!(destinations(&tabs, vec![alert]).next.is_none());
        let replacement = notice(&tabs, first);
        let updated = destinations(&tabs, vec![replacement]).next;
        assert_ne!(updated, targets.next);
        *tabs.get_mut(second).unwrap() = terminal();
        assert_ne!(destinations(&tabs, vec![replacement]).next, updated);
    }

    #[test]
    fn matching_output_belongs_to_its_roster_and_transfers_to_their_pane() {
        assert_eq!(
            source(NoticeTarget::GroupOutput {
                tab: 5,
                submission: 3,
                pane: 42,
                line_id: 7
            }),
            SourceId::Group(5)
        );
        assert_eq!(
            source(NoticeTarget::SftpTransfer {
                pane: 42,
                sequence: 3
            }),
            SourceId::Pane(42)
        );
    }
}
