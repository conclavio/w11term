use super::*;
use flame_graph::Connection;

/// Return to the exact SSH session a diagnostic draft or review came from.
/// Activating a link never reruns the review or dispatches a command.
#[derive(Clone, Copy)]
pub struct SourceLink {
    connection: Connection,
    epoch: u64,
}

impl SourceLink {
    fn tab(self, app: &TerminalApp) -> Option<TabId> {
        let tab = app.tab_for_pane(self.connection.pane)?;
        let Page::Terminal(live) = &app.tabs.get(tab)?.page else {
            return None;
        };
        (live.session.health_connection_generation()? == self.connection.generation).then_some(tab)
    }

    pub(in crate::app) fn view(
        app: &TerminalApp,
        connection: Connection,
        tool: &str,
        ctx: &ViewContext<TerminalApp>,
        action: impl Fn(Self) -> Message + 'static,
    ) -> Option<KeyedView> {
        let link = Self {
            connection,
            epoch: app.selection_epoch,
        };
        link.tab(app)?;
        let pane = connection.pane;
        Some(KeyedView::new(
            "capture-source",
            HyperlinkButton::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(format!("Return to {tool} source pane {pane}"))
                .on_click(ctx.callback(move |_| action(link)))
                .content(format!("Return to source pane {pane}")),
        ))
    }

    pub(in crate::app) fn follow(
        self,
        app: &mut TerminalApp,
        current: Option<Connection>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        // Recheck the draft, selection and SSH generation after the queued click.
        if self.epoch == app.selection_epoch
            && current == Some(self.connection)
            && app.picker.is_none()
            && app.switcher.is_none()
            && app.can_open_window_dialog()
            && let Some(tab) = self.tab(app)
            && app.tabs.active_id() != Some(tab)
            && app.tabs.select(tab)
        {
            app.sync_selection(ctx);
            app.activate(ctx);
        }
    }
}
