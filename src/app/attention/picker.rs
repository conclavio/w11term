//! Search retained alerts without invoking remote actions or acknowledging them.
use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::diagnostic_text::approval_text_preview;
use w11term::events::{Inbox, NoticeSource};

fn destination(tabs: &Tabs<AppTab>, target: NoticeTarget) -> Option<TabId> {
    match target.source() {
        NoticeSource::Pane(pane) => tabs
            .entries()
            .iter()
            .find(|entry| entry.value.pane_id() == Some(pane))
            .map(|entry| entry.id),
        NoticeSource::Group(tab) => {
            matches!(tabs.get(tab)?.page, Page::HostGroup(_)).then_some(tab)
        }
    }
}

fn rows(tabs: &Tabs<AppTab>, inbox: &Inbox, input: &str) -> Vec<Row> {
    let query = Query::alerts(input);
    let today = chrono::Local::now().date_naive();
    inbox
        .rows()
        .into_iter()
        .filter_map(|row| {
            let source = &tabs.get(destination(tabs, row.target)?)?.label;
            if !query.matches_alert(&row, source) {
                return None;
            }
            let detail = match row.target {
                NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
                    format!("Pane {pane}")
                }
                NoticeTarget::GroupCanary { submission, .. }
                | NoticeTarget::GroupRun { submission, .. }
                | NoticeTarget::GroupOutput { submission, .. }
                | NoticeTarget::GroupOutputMissing { submission, .. } => {
                    format!("Run {submission}")
                }
                NoticeTarget::GroupLogins { .. } => "Group logins".into(),
                NoticeTarget::GroupHealthWatch { watch, .. } => format!("Watch {watch}"),
            };
            let status = if row.unread { "Unread" } else { "Read" };
            let local = row.received_at.with_timezone(&chrono::Local).fixed_offset();
            let time = timestamp::captions(local, today).0;
            Some(Row {
                id: CommandId::FocusAlert(row.arrival_id(), row.target),
                label: format!("{status} · {}", approval_text_preview(&row.message, 680)),
                chord: format!("{time} · {detail} · {}", approval_text_preview(source, 200)),
                enabled: true,
            })
        })
        .collect()
}

impl TerminalApp {
    pub(in crate::app) fn alert_rows(&self, query: &str) -> Vec<Row> {
        rows(&self.tabs, &self.inbox, query)
    }

    pub(in crate::app) fn focus_alert(
        &mut self,
        arrival: u64,
        target: NoticeTarget,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(id) = destination(&self.tabs, target)
            && self
                .inbox
                .rows()
                .iter()
                .any(|row| row.arrival_id() == arrival && row.target == target)
            && self.tabs.select(id)
        {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::events::Events;

    #[test]
    fn results_follow_live_sessions_and_keep_repeated_messages_distinct() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(live_tab("Fleet".into(), Source::Demo, false));
        let pane = tabs.get(first).unwrap().pane_id().unwrap();
        let inbox = Inbox::new(|| {});
        let events = Events::default();
        events.connect_inbox(pane, "previous", &inbox);
        events.push("bell", serde_json::Value::Null);
        events.push("bell", serde_json::Value::Null);
        let hits = rows(&tabs, &inbox, &format!("flt pane:{pane} is:unread"));
        assert_eq!(hits.len(), 2);
        assert_ne!(hits[0].id, hits[1].id);
        assert!(hits[0].chord.ends_with("Fleet"));
        assert!(rows(&tabs, &inbox, "type:notification").is_empty());
        assert_eq!(inbox.unread_count(), 2);
        inbox.mark_read(pane, 2);
        assert_eq!(rows(&tabs, &inbox, "is:unread")[0].id, hits[1].id);
        assert_eq!(rows(&tabs, &inbox, "is:read")[0].id, hits[0].id);
        *tabs.get_mut(first).unwrap() = live_tab("Fleet".into(), Source::Demo, false);
        assert!(rows(&tabs, &inbox, "").is_empty());
    }
}
