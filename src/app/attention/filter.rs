use super::*;
const HELP: &str = "Search source or message, or try pane:17, run:3, is:read or is:unread.\nFor commands use exit:failed, exit:0, exit:17 or exit:unknown.\nFilter by type:bell, type:notification, type:ssh, type:sftp, type:command, type:program, type:output, type:recording or type:group.\nUse on:, before: or after: with a local date such as 2026-12-13.";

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
                    .automation_help_text(HELP)
                    .placeholder_text("Filter alerts, e.g. type:ssh or pane:17")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| Message::Attention(Action::Filter(scope, text))),
                    )
                    .tooltip_with(title_tools::below(HELP)),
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
        let id = notice_tab(target, |pane| self.tab_for_pane(pane));
        id.and_then(|id| self.tabs.get(id))
            .map_or(fallback, |tab| tab.label.as_str())
    }
}
