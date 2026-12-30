//! Read the same bounded Attention inbox used by the window. Only expose
//! routing IDs and optional display text, never the underlying actions.
use super::*;
use crate::diagnostic_text::approval_text_preview;
use crate::events::{NoticeCategory, NoticeTarget};
use crate::search::query::Query;

impl State {
    fn window_inbox(&self, window_id: WindowId) -> Result<Inbox> {
        self.windows
            .get(&window_id)
            .with_context(|| format!("unknown window {window_id}"))?
            .inbox
            .clone()
            .context("window inbox is unavailable")
    }
}

impl Registry {
    pub(in crate::control) fn mark_alerts_read(
        &self,
        window_id: WindowId,
        arrival_ids: &[u64],
    ) -> Result<Value> {
        let inbox = self.state.lock().unwrap().window_inbox(window_id)?;
        let marked = inbox.mark_arrivals_read(arrival_ids)?;
        Ok(json!({ "window_id": window_id, "marked": marked }))
    }

    pub(in crate::control) async fn list_alerts(&self, options: AlertList) -> Result<Value> {
        options.validate()?;
        let window_id = self.target_id(options.window_id.clone())?;
        let query = Query::alerts(options.filter.as_deref().unwrap_or_default());
        let deadline = options
            .timeout_seconds
            .map(|seconds| tokio::time::Instant::now() + Duration::from_secs(seconds));
        loop {
            let (inbox, tabs, wait) = {
                let state = self.state.lock().unwrap();
                let inbox = state.window_inbox(window_id)?;
                // Subscribe under the ownership lock and before reading the rows.
                // A pane move, new arrival or window close cannot slip between
                // the snapshot and the first poll of changed().
                let wait = deadline.map(|end| (end, inbox.subscribe()));
                let tabs = state
                    .panes
                    .iter()
                    .filter(|(_, (owner, _))| *owner == window_id)
                    .map(|(&id, (_, pane))| (id, pane.tab_id))
                    .collect::<BTreeMap<_, _>>();
                (inbox, tabs, wait)
            };
            let alerts = options.matching_rows(&inbox, &tabs, &query);
            if let Some((end, mut changes)) = wait
                && alerts.is_empty()
            {
                let timeout = "timed out waiting for matching alerts";
                ensure!(tokio::time::Instant::now() < end, "{timeout}");
                tokio::time::timeout_at(end, changes.changed())
                    .await
                    .context(timeout)?
                    .context("window inbox closed")?;
            } else {
                return Ok(json!({ "window_id": window_id, "alerts": alerts }));
            }
        }
    }
}

impl AlertList {
    fn matching_rows(&self, inbox: &Inbox, tabs: &BTreeMap<u64, u64>, query: &Query) -> Vec<Value> {
        let mut alerts = Vec::new();
        for notice in inbox.rows() {
            if (self.unread && !notice.unread)
                || self
                    .after_arrival
                    .is_some_and(|id| notice.arrival_id() <= id)
            {
                continue;
            }
            let (owner_pane, owner_tab) = match notice.target.source() {
                NoticeSource::Pane(id) => (Some(id), tabs.get(&id).copied()),
                NoticeSource::Group(id) => (None, Some(id)),
            };
            if (self.pane.is_some() && self.pane != owner_pane)
                || (self.tab_id.is_some() && self.tab_id != owner_tab)
                || !query.matches_alert(&notice, &notice.source)
            {
                continue;
            }
            let mut row = route(notice.target);
            row["arrival_id"] = notice.arrival_id().into();
            row["category"] = json!(notice.category);
            if notice.category == NoticeCategory::Command {
                row["exit_code"] = json!(notice.exit_code);
                // Use the immutable pair captured at completion. The pane may
                // have reconnected and reused a command ID since this alert.
                if let Some(link) = notice.command {
                    row["command_id"] = link.id.into();
                    row["connection_generation"] = link.generation.into();
                }
            }
            row["timestamp_ms"] = notice.received_at.timestamp_millis().into();
            row["received_at"] = notice
                .received_at
                .with_timezone(&chrono::Local)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, false)
                .into();
            row["unread"] = notice.unread.into();
            row["pane"] = owner_pane.into();
            row["tab_id"] = owner_tab.into();
            if self.include_text {
                row["source"] = approval_text_preview(&notice.source, 200).into();
                row["message"] = approval_text_preview(&notice.message, 680).into();
            }
            alerts.push(row);
        }
        alerts
    }
}

fn route(target: NoticeTarget) -> Value {
    match target {
        NoticeTarget::Pane { sequence, .. } => json!({"kind":"pane","sequence":sequence}),
        NoticeTarget::SftpTransfer { sequence, .. } => {
            json!({"kind":"sftp-transfer","sequence":sequence})
        }
        NoticeTarget::GroupRun { submission, .. } => {
            json!({"kind":"group-run","run_id":submission})
        }
        NoticeTarget::GroupCanary { submission, .. } => {
            json!({"kind":"group-canary","run_id":submission})
        }
        NoticeTarget::GroupOutput {
            submission,
            pane,
            line_id,
            ..
        } => {
            json!({"kind":"group-output","run_id":submission,"matched_pane":pane,"line_id":line_id})
        }
        NoticeTarget::GroupOutputMissing { submission, .. } => {
            json!({"kind":"group-output-missing","run_id":submission})
        }
        NoticeTarget::GroupLogins { sequence, .. } => {
            json!({"kind":"group-logins","sequence":sequence})
        }
        NoticeTarget::GroupHealthWatch { watch, .. } => {
            json!({"kind":"group-health-watch","watch_id":watch})
        }
    }
}
