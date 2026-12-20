use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use w11term::{
    control::SftpFolderSelection, diagnostic_text::ssh_endpoint, sftp::FolderComparisonReport,
};

mod bundle;
pub(in crate::app) mod deployment_compare;
mod deployment_review;
mod editor;
mod live;
mod policy;

static NEXT_REPORT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub enum Action {
    Open,
    OpenBundle,
    CompareBundles,
    OpenComparisonBundle,
    Bundle(bundle::Action),
    Compare(deployment_compare::Action),
    Loaded(u64, Result<Option<LoadedReport>, String>),
    Browse(u64, comparison::Action),
    Analyze(u64, Arc<()>, ReviewChoice),
    Resume(u64),
    Policy(u64, policy::Action),
    Live(u64, live::Action),
    OpenEditor(u64),
    Editor(u64, u64, editor::Action),
    Close(u64),
}

#[derive(Clone)]
pub struct LoadedReport {
    report: Arc<FolderComparisonReport>,
    outcome: Option<Arc<policy::Outcome>>,
}

impl LoadedReport {
    fn open(path: &Path) -> Result<Self> {
        Ok(Self::from_report(FolderComparisonReport::open(path)?))
    }

    fn from_report(report: FolderComparisonReport) -> Self {
        let outcome = report
            .deployment_policy
            .as_ref()
            .map(|policy| Arc::new(policy::Outcome::evaluate(&report, Arc::new(policy.clone()))));
        Self {
            report: Arc::new(report),
            outcome,
        }
    }
}

pub(in crate::app) struct Panel {
    ticket: u64,
    close_ticket: u64,
    diagnostic_ticket: Option<Arc<()>>,
    report: Option<Result<Arc<FolderComparisonReport>, String>>,
    browser: comparison::Browser,
    policy: policy::Checker,
    live: Option<live::Panel>,
    bundle: Option<bundle::Panel>,
    deployment_comparison: Option<deployment_compare::Panel>,
    editor: Option<editor::Panel>,
    closed: Callback<ContentDialogResult>,
}

impl Panel {
    fn new(context: &ComponentContext<TerminalApp>) -> Self {
        let ticket = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
        Self {
            ticket,
            close_ticket: ticket,
            diagnostic_ticket: None,
            report: None,
            browser: comparison::Browser::default(),
            policy: policy::Checker::default(),
            live: None,
            bundle: None,
            deployment_comparison: None,
            editor: None,
            closed: Self::close_callback(ticket, context),
        }
    }

    fn close_callback(
        ticket: u64,
        context: &ComponentContext<TerminalApp>,
    ) -> Callback<ContentDialogResult> {
        context
            .sender()
            .callback(move |_| Message::SavedFolderComparison(Action::Close(ticket)))
    }

    pub(in crate::app) fn resume_message(&self) -> Message {
        Message::SavedFolderComparison(Action::Resume(self.ticket))
    }

    fn renew_dialog(&mut self, context: &ComponentContext<TerminalApp>) {
        // The previous ContentDialog may still post Closed or a click. Neither
        // may affect the reopened report, even when its rows are unchanged.
        self.ticket = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
        self.close_ticket = self.ticket;
        self.closed = Self::close_callback(self.ticket, context);
    }

    fn set_report(&mut self, report: Arc<FolderComparisonReport>) {
        self.browser = comparison::Browser::saved(
            &report.comparison,
            &report.checks,
            report.has_matching_file_rows,
        );
        self.report = Some(Ok(report));
    }

    fn reset_report(&mut self) {
        self.ticket = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
        self.report = None;
        self.browser = comparison::Browser::default();
        self.policy = policy::Checker::default();
        self.editor = None;
    }

    fn open_captured_report(
        &mut self,
        read: impl FnOnce() -> Result<FolderComparisonReport> + Send + 'static,
        context: &ComponentContext<TerminalApp>,
    ) {
        self.reset_report();
        let ticket = self.ticket;
        let ready = move |result| Message::SavedFolderComparison(Action::Loaded(ticket, result));
        context.spawn_background_with_rejection(
            move |_| {
                ready(
                    read()
                        .map(LoadedReport::from_report)
                        .map(Some)
                        .map_err(|error| format!("{error:#}")),
                )
            },
            ready(Err("The captured report reader is unavailable.".into())),
        );
    }

    fn open_editor(&mut self) {
        if self.editor.is_some()
            || !self.policy.ready()
            || self.live.as_ref().is_some_and(|live| !live.ready())
        {
            return;
        }
        let (selection, sources) = match &self.report {
            Some(Ok(report)) => (
                self.policy.selection(),
                w11term::sftp::folder_check::recorded_sources(report),
            ),
            None if let Some(live) = &self.live => (live.selection(), live.sources()),
            _ => return,
        };
        self.editor = Some(editor::Panel::new(selection, sources));
    }

    fn can_analyze_report(&self) -> bool {
        self.diagnostic_ticket.is_none()
            && self.live.as_ref().is_none_or(live::Panel::ready)
            && self.bundle.as_ref().is_none_or(|bundle| bundle.report_open)
            && self
                .deployment_comparison
                .as_ref()
                .is_none_or(deployment_compare::Panel::can_leave_report)
            && self.editor.is_none()
            && self.policy.ready()
    }

    fn choose_analysis(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<openrouter_assistance::QuoteTarget>,
        available: bool,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        if self.diagnostic_ticket.is_some() {
            return None;
        }
        if let Some(comparison) = &mut self.deployment_comparison
            && !comparison.report_open
        {
            return comparison.choose_analysis(revision, choice, current, available);
        }
        if let Some(bundle) = &mut self.bundle
            && !bundle.report_open
        {
            return bundle.choose_analysis(revision, choice, current, available);
        }
        if !self.can_analyze_report() {
            return None;
        }
        let report = self.report.as_ref()?.as_ref().ok()?;
        if self.policy.showing_findings() {
            self.policy
                .choose_analysis(revision, choice, current, available)
        } else {
            self.browser.choose_analysis(
                &report.comparison,
                &report.checks,
                revision,
                choice,
                current,
                available,
            )
        }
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
                super::Action::Analyze(revision, choice) => {
                    Message::SavedFolderComparison(Action::Analyze(ticket, revision, choice))
                }
                _ => Message::ControlIdle,
            },
            0,
            comparison::Controls::Saved {
                reference_label: &reference_label,
                analyze: self.can_analyze_report(),
            },
            &report.checks,
        ));
        StackPanel::new()
            .min_width(290.0)
            .spacing(8.0)
            .keyed_children(rows)
    }

    pub(in crate::app) fn dialog(&self, context: &ViewContext<TerminalApp>) -> Option<View> {
        let body = if let Some(panel) = &self.deployment_comparison
            && !panel.report_open
        {
            panel.view(self.ticket, context)?
        } else if let Some(bundle) = &self.bundle
            && !bundle.report_open
        {
            bundle.summary(self.ticket, context)?
        } else if let Some(editor) = &self.editor {
            editor.view(self.ticket, context)
        } else {
            match self.report.as_ref() {
                Some(Ok(_)) if self.policy.showing_findings() => {
                    self.policy
                        .findings(self.ticket, self.can_analyze_report(), context)
                }
                Some(Ok(report)) => self.report_view(report, context),
                Some(Err(error)) => TextBlock::new()
                    .text(format!(
                        "Could not open the saved folder comparison. {error}"
                    ))
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
                None if self.bundle.is_some() || self.deployment_comparison.is_some() => {
                    TextBlock::new().text("Opening captured report…").into()
                }
                None => self.live.as_ref()?.review(self.ticket, context),
            }
        };
        let can_go_back = self.editor.as_ref().is_none_or(|editor| !editor.saving());
        let body = if self
            .deployment_comparison
            .as_ref()
            .is_some_and(|panel| panel.report_open)
        {
            deployment_compare::with_back(self.ticket, can_go_back, body, context)
        } else if self
            .bundle
            .as_ref()
            .is_some_and(|bundle| bundle.report_open)
        {
            bundle::with_back(self.ticket, can_go_back, body, context)
        } else {
            body
        };
        let (title, close) = if self.deployment_comparison.is_some() {
            ("Deployment comparison", "Close deployment comparison")
        } else if self.bundle.is_some() {
            ("Saved deployment evidence", "Close deployment evidence")
        } else if self.live.is_some() {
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
    pub(in crate::app) fn saved_deployment_open_ticket(&self) -> Option<Arc<()>> {
        self.saved_folder_comparison
            .as_ref()?
            .diagnostic_ticket
            .clone()
    }

    pub(in crate::app::file_drawer) fn open_live_folder_check(
        &mut self,
        target: SftpFolderSelection,
        destination: String,
        reference: Arc<FolderInventory>,
        context: &ComponentContext<Self>,
    ) {
        if !self.can_open_window_dialog() {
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
            Action::OpenBundle => self.open_deployment_bundle(context),
            Action::CompareBundles => self.open_deployment_comparison(false, context),
            Action::OpenComparisonBundle => self.open_deployment_comparison(true, context),
            Action::Bundle(action) => self.deployment_bundle_action(action, context),
            Action::Compare(action) => self.deployment_comparison_action(action, context),
            Action::Open => {
                let owner = crate::input::window().map(|window| window.0 as usize);
                self.load_saved_folder_comparison(
                    move || {
                        let owner = owner.context("The window is unavailable")?;
                        file_picker::pick(owner, file_picker::Purpose::OpenFolderComparisonReport)?
                            .map(|file| LoadedReport::open(&file.path))
                            .transpose()
                    },
                    context,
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
                    Ok(Some(loaded)) => {
                        panel.set_report(loaded.report);
                        if let Some(outcome) = loaded.outcome {
                            panel.policy.set_outcome(outcome);
                        }
                    }
                    Ok(None) => self.close_saved_folder_comparison(context),
                    Err(error) => panel.report = Some(Err(error)),
                }
            }
            Action::Analyze(ticket, revision, choice) => {
                let current = self.file_question(None);
                let available = self.analysis_available();
                let Some((target, text)) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                    .and_then(|panel| panel.choose_analysis(&revision, choice, current, available))
                else {
                    return;
                };
                let Some(panel) = self.saved_folder_comparison.take() else {
                    return;
                };
                // A directly launched ZIP can have no other tab. Dismiss only
                // the modal here, leaving the diagnostics window alive.
                self.keyboard.set_modal(false);
                if self.review_file_text(None, target, text, context)
                    && let Some(id) = self.tabs.active_id()
                    && let Some(Page::OpenRouter(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    page.file_return = Some(analysis::Return::Saved(Box::new(panel)));
                } else {
                    self.saved_folder_comparison = Some(panel);
                    self.keyboard.set_modal(true);
                }
            }
            Action::Resume(ticket) => {
                if !matches!(self.toolbar_back(), Some(Message::SavedFolderComparison(Action::Resume(current))) if ticket == current)
                {
                    return;
                }
                if let Some(id) = self.tabs.active_id()
                    && let Some(Page::OpenRouter(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    && let Some(analysis::Return::Saved(mut panel)) = page.file_return.take()
                {
                    panel.renew_dialog(context);
                    self.saved_folder_comparison = Some(*panel);
                    self.keyboard.set_modal(true);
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
            Action::OpenEditor(ticket) => {
                if let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                {
                    panel.open_editor();
                }
            }
            Action::Editor(ticket, id, action) => {
                let Some(panel) = self
                    .saved_folder_comparison
                    .as_mut()
                    .filter(|panel| panel.ticket == ticket)
                else {
                    return;
                };
                let Some(editor) = panel.editor.as_mut().filter(|editor| editor.id == id) else {
                    return;
                };
                if matches!(action, editor::Action::Back) && !editor.saving() {
                    panel.editor = None;
                } else if let Some(selection) = editor.update(ticket, action, context) {
                    panel.editor = None;
                    if let Some(Ok(report)) = &panel.report {
                        panel
                            .policy
                            .apply_selection(ticket, report, selection, context);
                    } else if let Some(live) = &mut panel.live {
                        live.use_selection(selection);
                    }
                }
            }
            Action::Close(ticket)
                if self
                    .saved_folder_comparison
                    .as_ref()
                    .is_some_and(|panel| panel.close_ticket == ticket) =>
            {
                self.close_saved_folder_comparison(context);
            }
            _ => {}
        }
    }

    pub(in crate::app) fn open_saved_deployment_evidence(
        &mut self,
        path: std::path::PathBuf,
        context: &ComponentContext<Self>,
    ) {
        self.load_saved_folder_comparison(move || LoadedReport::open(&path).map(Some), context);
    }

    fn load_saved_folder_comparison(
        &mut self,
        load: impl FnOnce() -> Result<Option<LoadedReport>> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        if !self.can_open_window_dialog() {
            return;
        }
        let panel = Panel::new(context);
        let ticket = panel.ticket;
        self.saved_folder_comparison = Some(panel);
        self.keyboard.set_modal(true);
        let ready = move |result| Message::SavedFolderComparison(Action::Loaded(ticket, result));
        let rejected = ready(Err("The folder comparison reader is unavailable.".into()));
        context.spawn_background_with_rejection(
            move |_| ready(load().map_err(|error| format!("{error:#}"))),
            rejected,
        );
    }

    fn close_saved_folder_comparison(&mut self, context: &ComponentContext<Self>) {
        let deployment = self.saved_folder_comparison.take().is_some_and(|panel| {
            if let Some(ticket) = &panel.diagnostic_ticket {
                self.diagnostic_control.cancel(ticket);
            }
            panel.bundle.is_some() || panel.deployment_comparison.is_some()
        });
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        } else if deployment && self.diagnostics_title().is_none() {
            self.close_empty_diagnostics_window(context);
        }
    }
}
