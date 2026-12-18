//! Exact alert predicates share the palette's quoting, exclusions and alternatives.
use super::{Query, Subject, Syntax, fuzzy, tokenize};
use crate::events::{Notice, NoticeCategory, NoticeTarget};
use chrono::{Local, NaiveDate};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Unread(bool),
    Category(NoticeCategory),
    Exit(Option<i32>),
    Failed,
    Pane(u64),
    Run(u64),
    On(NaiveDate),
    Before(NaiveDate),
    After(NaiveDate),
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (key, value) = text.split_once(':')?;
        Some(match (key, value) {
            ("is", "unread") => Self::Unread(true),
            ("is", "read") => Self::Unread(false),
            ("type", _) => Self::Category(serde_json::from_value(value.into()).ok()?),
            ("exit", "failed") => Self::Failed,
            ("exit", "unknown") => Self::Exit(None),
            ("exit", _) => Self::Exit(Some(value.parse().ok()?)),
            ("pane", _) => Self::Pane(value.parse().ok()?),
            ("run", _) => Self::Run(value.parse().ok()?),
            ("on", _) => Self::On(value.parse().ok()?),
            ("before", _) => Self::Before(value.parse().ok()?),
            ("after", _) => Self::After(value.parse().ok()?),
            _ => return None,
        })
    }

    pub(super) fn matches(self, row: &Notice) -> bool {
        let day = || row.received_at.with_timezone(&Local).date_naive();
        match self {
            Self::Unread(wanted) => row.unread == wanted,
            Self::Category(category) => row.category == category,
            Self::Exit(code) => row.category == NoticeCategory::Command && row.exit_code == code,
            Self::Failed => {
                row.category == NoticeCategory::Command
                    && row.exit_code.is_some_and(|code| code != 0)
            }
            Self::Pane(id) => position(row.target) == Some(Position::Pane(id)),
            Self::Run(id) => position(row.target) == Some(Position::Run(id)),
            Self::On(date) => day() == date,
            Self::Before(date) => day() < date,
            Self::After(date) => day() > date,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Position {
    Pane(u64),
    Run(u64),
}

fn position(target: NoticeTarget) -> Option<Position> {
    match target {
        NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
            Some(Position::Pane(pane))
        }
        NoticeTarget::GroupRun { submission, .. }
        | NoticeTarget::GroupCanary { submission, .. }
        | NoticeTarget::GroupOutput { submission, .. }
        | NoticeTarget::GroupOutputMissing { submission, .. } => Some(Position::Run(submission)),
        NoticeTarget::GroupLogins { .. } | NoticeTarget::GroupHealthWatch { .. } => None,
    }
}

impl Query {
    pub fn alerts(input: &str) -> Self {
        let folded = input.to_lowercase();
        Self::from_tokens(
            tokenize(&folded),
            fuzzy::can_abbreviate_name,
            Syntax::Alerts,
        )
    }

    pub fn matches_alert(&self, row: &Notice, source: &str) -> bool {
        if self.is_empty() {
            return true;
        }
        let label = match position(row.target) {
            Some(Position::Pane(id)) => format!("Pane {id}"),
            Some(Position::Run(id)) => format!("Run {id}"),
            None => String::new(),
        };
        self.rank_scoped_fields(
            [(source, true), (&row.message, true), (&label, false)].into_iter(),
            Some(Subject::Alert(row)),
        )
        .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Events, Inbox};
    use serde_json::json;

    #[test]
    fn searches_source_and_text_together_without_mixing_pane_and_run_numbers() {
        let inbox = Inbox::new(|| {});
        let events = Events::default();
        events.connect_inbox(17, "West Cluster", &inbox);
        events.push(
            "sftp-transfer",
            json!({"background":true,"message":"Build finished · 雪"}),
        );
        inbox.group_canary_finished(7, 17, "West Cluster", "Build finished · 雪", true);
        let rows = inbox.rows();
        let (run, pane) = (&rows[0], &rows[1]);
        let found = |s, row: &Notice| Query::alerts(s).matches_alert(row, &row.source);
        assert!(found("wstcl bldfn 雪 !east", pane));
        assert!(!found("wstcl !finished", pane));
        assert!(found(r"^pane\ 17$", pane));
        assert!(!found(r"^pane\ 17$", run));
        assert!(found(r"^run\ 17$", run));
        assert!(!found("31", run));
        assert!(found("type:sftp pane:17 !run:17", pane));
        assert!(found("type:group run:17 !pane:17", run));
        assert!(!found("run:1 | pane:1", run));
        assert!(!found("pane:1 | run:17", pane));
    }

    #[test]
    fn alert_metadata_is_exact_even_when_message_text_imitates_another_event() {
        let inbox = Inbox::new(|| {});
        let events = Events::default();
        events.connect_inbox(4, "East", &inbox);
        events.push(
            "notification",
            json!({"title":"Bell type:bell is:unread pane:3"}),
        );
        inbox.mark_all_read();
        events.push("bell", json!(null));
        let rows = inbox.rows();
        let found = |query, i: usize| Query::alerts(query).matches_alert(&rows[i], "East");
        assert!(!found("type:bell", 1));
        assert!(!found("is:unread", 1));
        assert!(!found("pane:3", 1));
        assert!(found("type:bell | type:notification is:read !pane:3", 1));
        assert!(found("TYPE:Bell !is:read", 0));
        assert!(found("'type:bell 'is:unread", 1));
        assert!(
            Query::names_and_details("type:bell")
                .rank_text_fields([("type:bell", true)].into_iter())
                .is_some()
        );
    }

    #[test]
    fn command_exit_filters_use_reported_status_and_skip_unrelated_alerts() {
        let inbox = Inbox::new(|| {});
        let events = Events::default();
        events.connect_inbox(4, "East", &inbox);
        events.push(
            "notification",
            json!({"title":"exit:17 exit:failed exit:unknown exit:no", "exit_code":17}),
        );
        events.push("command-finished", json!({"exit_code":null}));
        events.push("command-finished", json!({"exit_code":0}));
        events.push("command-finished", json!({"exit_code":-1}));
        inbox.mark_all_read();
        events.push("command-finished", json!({"exit_code":17}));
        let rows = inbox.rows();
        let hits = |s: &str| {
            let query = Query::alerts(s);
            rows.iter()
                .enumerate()
                .filter_map(|(index, row)| query.matches_alert(row, &row.source).then_some(index))
                .collect::<Vec<_>>()
        };
        assert_eq!(hits("EXIT:failed"), [0, 1]);
        assert_eq!(hits("is:unread exit:failed pane:4"), [0]);
        assert_eq!(hits("exit:17"), [0]);
        assert!(hits("exit:1").is_empty());
        assert_eq!(hits("exit:-1 | exit:0"), [1, 2]);
        assert_eq!(hits("exit:unknown"), [3]);
        assert_eq!(hits("type:command !exit:failed !exit:unknown"), [2]);
        assert_eq!(hits("'exit:failed"), [4]);
        assert_eq!(hits("exit:no"), [4]);
    }

    #[test]
    fn date_filters_use_local_calendar_days_and_exclude_range_endpoints() {
        let inbox = Inbox::new(|| {});
        inbox.group_health_watch_needs_attention(5, 7, "East", "Load");
        let mut row = inbox.rows().remove(0);
        row.received_at = "2026-01-01T00:01:00Z".parse().unwrap();
        let day = row.received_at.with_timezone(&Local).date_naive();
        let found = |s: &str| Query::alerts(s).matches_alert(&row, "East");
        assert!(found(&format!("on:{day} type:group")));
        assert!(!found(&format!("after:{day} | before:{day}")));
        assert!(found(&format!(
            "after:{} before:{}",
            day.pred_opt().unwrap(),
            day.succ_opt().unwrap()
        )));
    }
}
