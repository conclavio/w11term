use super::*;
use command_palette::query::Query;

#[derive(Default)]
pub(super) struct Filter {
    pub(super) query: String,
    pub(super) unread_only: bool,
}

impl Filter {
    pub(super) fn active(&self) -> bool {
        self.unread_only || !self.query.trim().is_empty()
    }

    pub(super) fn controls(&self, scope: InboxScope, ctx: &ViewContext<TerminalApp>) -> View {
        Grid::new()
            .grid_row(1)
            .column_spacing(12.0)
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBox::new()
                    .automation_name("Filter alerts")
                    .placeholder_text("Filter by source, message, pane or run")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| Message::Attention(Action::Filter(scope, text))),
                    ),
                CheckBox::new()
                    .grid_column(1)
                    .min_width(0.0)
                    .automation_name("Unread only")
                    .is_checked(self.unread_only)
                    .on_is_checked_changed(ctx.callback(move |value| {
                        Message::Attention(Action::UnreadOnly(scope, value))
                    }))
                    .content("Unread only"),
            ))
    }
}

impl TerminalApp {
    pub(super) fn inbox_filter_mut(&mut self, scope: InboxScope) -> Option<&mut Filter> {
        let id = self.tabs.active_id()?;
        match &mut self.tabs.get_mut(id)?.page {
            Page::Attention(state)
                if state.scope == scope && matches!(state.page, AttentionPage::Inbox) =>
            {
                Some(&mut state.filter)
            }
            _ => None,
        }
    }

    pub(super) fn alert_source<'a>(&'a self, target: NoticeTarget, fallback: &'a str) -> &'a str {
        let id = match target {
            NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
                self.tab_for_pane(pane)
            }
            _ => notice_tab(target, |_| None),
        };
        id.and_then(|id| self.tabs.get(id))
            .map_or(fallback, |tab| tab.label.as_str())
    }
}

pub(super) fn matches(query: &Query, target: NoticeTarget, source: &str, message: &str) -> bool {
    let position = match target {
        NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
            format!("Pane {pane}")
        }
        NoticeTarget::GroupRun { submission, .. }
        | NoticeTarget::GroupCanary { submission, .. }
        | NoticeTarget::GroupOutput { submission, .. }
        | NoticeTarget::GroupOutputMissing { submission, .. } => format!("Run {submission}"),
        NoticeTarget::GroupLogins { .. } | NoticeTarget::GroupHealthWatch { .. } => String::new(),
    };
    query
        .rank_text_fields([(source, true), (message, true), (&position, false)].into_iter())
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_source_and_text_together_without_mixing_pane_and_run_numbers() {
        let pane = NoticeTarget::SftpTransfer {
            pane: 17,
            sequence: 21,
        };
        let run = NoticeTarget::GroupOutput {
            tab: 7,
            submission: 17,
            pane: 5,
            line_id: 31,
        };
        let found = |s, target| {
            matches(
                &Query::names_and_details(s),
                target,
                "West Cluster",
                "Build finished · 雪",
            )
        };
        assert!(found("wstcl bldfn 雪 !east", pane));
        assert!(!found("wstcl !finished", pane));
        assert!(found(r"^pane\ 17$", pane));
        assert!(!found(r"^pane\ 17$", run));
        assert!(found(r"^run\ 17$", run));
        assert!(!found("31", run));
    }
}
