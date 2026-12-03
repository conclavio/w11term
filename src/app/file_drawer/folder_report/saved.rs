use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use w11term::{
    control::SftpFolderSelection, diagnostic_text::ssh_endpoint, sftp::FolderComparisonReport,
};

mod live;
mod policy;

static NEXT_REPORT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub enum Action {
    Open,
    Loaded(u64, Result<Option<Arc<FolderComparisonReport>>, String>),
    Browse(u64, comparison::Action),
    Policy(u64, policy::Action),
    Live(u64, live::Action),
    Close(u64),
}

pub(in crate::app) struct Panel {
    ticket: u64,
    report: Option<Result<Arc<FolderComparisonReport>, String>>,
    browser: comparison::Browser,
    policy: policy::Checker,
    live: Option<live::Panel>,
    closed: Callback<ContentDialogResult>,
}

impl Panel {
    fn new(context: &ComponentContext<TerminalApp>) -> Self {
        let ticket = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
        Self {
            ticket,
            report: None,
            browser: comparison::Browser::default(),
            policy: policy::Checker::default(),
            live: None,
            // WinUI keeps the original Closed subscription while the dialog is open.
            closed: context
                .sender()
                .callback(move |_| Message::SavedFolderComparison(Action::Close(ticket))),
        }
    }

    fn set_report(&mut self, report: Arc<FolderComparisonReport>) {
        self.browser = comparison::Browser::saved(
            &report.comparison,
            &report.checks,
            report.has_matching_file_rows,
        );
        self.report = Some(Ok(report));
    }

    fn report_view(
        &self,
        report: &FolderComparisonReport,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let route = ssh_endpoint(&report.ssh.user, &report.ssh.host, report.ssh.port);
        let current = report.current_destination.as_deref().unwrap_or(&route);
        let comparison = &report.comparison;
        let reference_label = match comparison.reference_origin {
            FolderOrigin::Windows => {
                format!("Windows reference folder  {}", comparison.reference_root)
            }
            FolderOrigin::Remote if comparison.reference_saved_source.is_some() => {
                format!("Saved reference folder  {}", comparison.reference_root)
            }
            FolderOrigin::Remote => format!(
                "Reference folder  {} · {}",
                report.reference_destination.as_deref().unwrap_or(&route),
                comparison.reference_root,
            ),
        };
        let mut rows = vec![
            KeyedView::new("policy-checker", self.policy.controls(self.ticket, context)),
            KeyedView::new(
                "current-folder",
                TextBlock::new()
                    .text(format!(
                        "Current folder  {current} · {}",
                        comparison.current_root
                    ))
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ];
        if let Some(live) = &self.live {
            rows.insert(
                0,
                KeyedView::new("live-evidence", live.export_controls(self.ticket, context)),
            );
        }
        if !report.has_matching_file_rows && comparison.matching > 0 {
            rows.push(KeyedView::new(
                "earlier-format",
                TextBlock::new()
                    .text("This report was saved before matching-file rows were included.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let ticket = self.ticket;
        rows.extend(self.browser.rows(
            comparison,
            context,
            move |action| match action {
                super::Action::Browse(action) => {
                    Message::SavedFolderComparison(Action::Browse(ticket, action))
                }
                _ => Message::ControlIdle,
            },
            0,
            comparison::Controls::Saved {
                reference_label: &reference_label,
            },
            &report.checks,
        ));
        StackPanel::new()
            .min_width(290.0)
            .spacing(8.0)
            .keyed_children(rows)
    }

    pub(in crate::app) fn dialog(&self, context: &ViewContext<TerminalApp>) -> Option<View> {
        let body = match self.report.as_ref() {
            Some(Ok(_)) if self.policy.showing_findings() => {
                self.policy.findings(self.ticket, context)
            }
            Some(Ok(report)) => self.report_view(report, context),
            Some(Err(error)) => TextBlock::new()
                .text(format!(
                    "Could not open the saved folder comparison. {error}"
                ))
                .text_wrapping(TextWrapping::Wrap)
                .into(),
            None => self.live.as_ref()?.review(self.ticket, context),
        };
        let (title, close) = if self.live.is_some() {
            ("Check live deployment", "Close deployment check")
        } else {
            ("Saved folder comparison", "Close saved report")
        };
        Some(
            ContentDialog::new()
                .title(title)
                .close_button_text(close)
                .is_open(true)
                .on_closed(self.closed.clone())
                .content(body),
        )
    }
}

impl TerminalApp {
    pub(in crate::app::file_drawer) fn open_live_folder_check(
        &mut self,
        target: SftpFolderSelection,
        destination: String,
        reference: Arc<FolderInventory>,
        context: &ComponentContext<Self>,
    ) {
        if !self.can_show_offline_file_dialog() {
            return;
        }
        let mut panel = Panel::new(context);
        panel.live = Some(live::Panel::new(target, destination, reference));
        self.saved_folder_comparison = Some(panel);
        self.keyboard.set_modal(true);
    }

    pub(in crate::app) fn saved_folder_comparison_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open if self.can_show_offline_file_dialog() => {
                let panel = Panel::new(context);
                let ticket = panel.ticket;
                self.saved_folder_comparison = Some(panel);
                self.keyboard.set_modal(true);
                let owner = crate::input::window().map(|window| window.0 as usize);
                let ready =
                    move |result| Message::SavedFolderComparison(Action::Loaded(ticket, result));
                let rejected = ready(Err("The folder comparison reader is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        let opened = (|| -> Result<Option<Arc<FolderComparisonReport>>> {
                            let owner = owner.context("The window is unavailable")?;
                            file_picker::pick(
                                owner,
                                file_picker::Purpose::OpenFolderComparisonReport,
                            )?
                            .map(|file| FolderComparisonReport::open(&file.path).map(Arc::new))
                            .transpose()
                        })();
                        ready(opened.map_err(|error| format!("{error:#}")))
                    },
                    rejected,
                );
            }
            Action::Loaded(ticket, result) => {
                let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                else {
                    return;
                };
                match result {
                    Ok(Some(report)) => {
                        panel.set_report(report);
                    }
                    Ok(None) => self.close_saved_folder_comparison(),
                    Err(error) => panel.report = Some(Err(error)),
                }
            }
            Action::Browse(ticket, action) => {
                if let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                    && let Some(Ok(report)) = &panel.report
                {
                    panel
                        .browser
                        .update(&report.comparison, &report.checks, action);
                }
            }
            Action::Policy(ticket, action) => {
                if let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                    && let Some(Ok(report)) = &panel.report
                {
                    panel.policy.update(ticket, report, action, context);
                }
            }
            Action::Live(ticket, action) => {
                if let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                    && let Some(live) = &mut panel.live
                    && let Some(result) = live.update(
                        ticket,
                        panel
                            .report
                            .as_ref()
                            .and_then(|report| report.as_ref().ok()),
                        action,
                        &self.registry,
                        context,
                    )
                {
                    panel.set_report(result.report.clone());
                    panel.policy.set_outcome(result.outcome.clone());
                }
            }
            Action::Close(ticket)
                if self
                    .saved_folder_comparison
                    .as_ref()
                    .is_some_and(|panel| panel.ticket == ticket) =>
            {
                self.close_saved_folder_comparison();
            }
            _ => {}
        }
    }

    fn close_saved_folder_comparison(&mut self) {
        self.saved_folder_comparison = None;
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        }
    }
}
