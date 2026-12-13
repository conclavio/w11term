//! Read the same bounded Attention inbox used by the window. Only expose
//! routing IDs and optional display text, never the underlying actions.
use super::*;
use crate::diagnostic_text::approval_text_preview;
use crate::events::NoticeTarget;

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

    pub(in crate::control) fn list_alerts(&self, options: AlertList) -> Result<Value> {
        options.validate()?;
        let window_id = self.target_id(options.window_id)?;
        let query =
            crate::search::query::Query::alerts(options.filter.as_deref().unwrap_or_default());
        let (inbox, tabs) = {
            let state = self.state.lock().unwrap();
            let inbox = state.window_inbox(window_id)?;
            let tabs = state
                .panes
                .iter()
                .filter(|(_, (owner, _))| *owner == window_id)
                .map(|(&id, (_, pane))| (id, pane.tab_id))
                .collect::<BTreeMap<_, _>>();
            (inbox, tabs)
        };
        let mut alerts = Vec::new();
        for notice in inbox.rows() {
            if (options.unread && !notice.unread)
                || options
                    .after_arrival
                    .is_some_and(|id| notice.arrival_id() <= id)
            {
                continue;
            }
            let (owner_pane, owner_tab) = match notice.target.source() {
                NoticeSource::Pane(id) => (Some(id), tabs.get(&id).copied()),
                NoticeSource::Group(id) => (None, Some(id)),
            };
            if (options.pane.is_some() && options.pane != owner_pane)
                || (options.tab_id.is_some() && options.tab_id != owner_tab)
                || !query.matches_alert(&notice, &notice.source)
            {
                continue;
            }
            let mut row = route(notice.target);
            row["arrival_id"] = notice.arrival_id().into();
            row["category"] = json!(notice.category);
            row["timestamp_ms"] = notice.received_at.timestamp_millis().into();
            row["received_at"] = notice
                .received_at
                .with_timezone(&chrono::Local)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, false)
                .into();
            row["unread"] = notice.unread.into();
            row["pane"] = owner_pane.into();
            row["tab_id"] = owner_tab.into();
            if options.include_text {
                row["source"] = approval_text_preview(&notice.source, 200).into();
                row["message"] = approval_text_preview(&notice.message, 680).into();
            }
            alerts.push(row);
        }
        Ok(json!({ "window_id": window_id, "alerts": alerts }))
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
