//! Traverse unread sources and waiting panes without responding to a program.
use super::*;
use std::collections::BTreeSet;
use w11term::events::Inbox;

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

fn source_for(tabs: &Tabs<AppTab>, id: TabId) -> Option<SourceId> {
    let tab = tabs.get(id)?;
    Some(match tab.page {
        Page::HostGroup(_) => SourceId::Group(id),
        _ => SourceId::Pane(tab.pane_id()?),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadTarget {
    origin: SourceId,
    arrivals: Arc<BTreeSet<u64>>,
}

impl ReadTarget {
    fn capture(inbox: &Inbox, origin: SourceId) -> Option<Self> {
        let arrivals = inbox.unread_arrivals_matching(|target| source(target) == origin);
        (!arrivals.is_empty()).then(|| Self {
            origin,
            arrivals: Arc::new(arrivals),
        })
    }

    fn acknowledge(&self, inbox: &Inbox, current: Option<SourceId>) {
        if current == Some(self.origin) {
            inbox.mark_notices_read(|row| {
                self.arrivals.contains(&row.arrival_id()) && source(row.target) == self.origin
            });
        }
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
    if unread.is_empty() {
        return Destinations::default();
    }
    let sources: BTreeSet<_> = unread.into_iter().map(source).collect();
    matching_destinations(tabs, |_, source| sources.contains(&source))
}

fn matching_destinations(
    tabs: &Tabs<AppTab>,
    matches: impl Fn(TabId, SourceId) -> bool,
) -> Destinations {
    let Some(from) = tabs.active_id() else {
        return Destinations::default();
    };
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
            let source = source_for(tabs, to)?;
            matches(to, source).then_some(FocusTarget {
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
    pub(in crate::app) fn unread_source(&self) -> Option<ReadTarget> {
        ReadTarget::capture(&self.inbox, source_for(&self.tabs, self.tabs.active_id()?)?)
    }

    pub(in crate::app) fn mark_source_read(&self, target: ReadTarget) {
        target.acknowledge(
            &self.inbox,
            self.tabs
                .active_id()
                .and_then(|id| source_for(&self.tabs, id)),
        );
    }

    pub(in crate::app) fn unread_destinations(&self) -> Destinations {
        destinations(&self.tabs, self.inbox.unread_targets())
    }

    pub(in crate::app) fn waiting_destinations(&self) -> Destinations {
        use w11term::events::activity::{ActivityKind, Report};

        matching_destinations(&self.tabs, |to, _| {
            let Some(Page::Terminal(pane)) = self.tabs.get(to).map(|tab| &tab.page) else {
                return false;
            };
            let (progress, program) = pane.session.events.terminal_activity();
            Report::from_reports(progress, program.as_deref())
                .is_some_and(|report| report.state == ActivityKind::Waiting)
        })
    }

    pub(in crate::app) fn focus_source(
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
    fn waiting_navigation_skips_the_current_pane_and_revalidates_live_matches() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(terminal());
        let local = tabs.insert(terminal());
        let right = tabs.split(left, terminal(), Axis::Columns).unwrap();
        tabs.select(local);
        let waiting = |ids: &[TabId]| matching_destinations(&tabs, |id, _| ids.contains(&id));
        let targets = waiting(&[right, local, left]);
        assert_eq!(targets.next.unwrap().to, left);
        assert_eq!(targets.previous.unwrap().to, right);
        assert_ne!(waiting(&[right]).next, targets.next);
        assert_eq!(waiting(&[right]).next, targets.previous);
        assert_eq!(waiting(&[local]).next, None);
        assert_eq!(waiting(&[]).previous, None);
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
    fn source_acknowledgement_checks_focus_and_only_reads_the_original_arrivals() {
        let inbox = Inbox::new(|| {});
        let group = SourceId::Group(17);
        assert!(ReadTarget::capture(&inbox, group).is_none());
        inbox.group_health_watch_needs_attention(17, 1, "West", "Alert");
        inbox.group_connections_finished(17, 2, "West", vec![]);
        inbox.group_health_watch_needs_attention(18, 1, "East", "Alert");
        let offered = ReadTarget::capture(&inbox, group).unwrap();
        inbox.group_health_watch_needs_attention(17, 3, "West", "New arrival");
        offered.acknowledge(&inbox, Some(SourceId::Pane(17)));
        assert_eq!(inbox.unread_count(), 4);
        offered.acknowledge(&inbox, Some(group));
        assert_eq!(inbox.unread_count(), 2);
        assert_eq!(
            inbox
                .rows()
                .iter()
                .map(|row| row.unread)
                .collect::<Vec<_>>(),
            [true, true, false, false]
        );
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
