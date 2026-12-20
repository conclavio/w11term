use super::*;
use crate::app::file_drawer::analysis;
use crate::app::file_drawer::folder_report::saved::deployment_compare::CapturedComparison;
use std::{num::NonZeroU64, path::PathBuf};
use w11term::{
    control::{
        SFTP_DEPLOYMENT_MAX_TARGETS, SftpDeploymentBatch, SftpDeploymentTarget, SftpRosterMember,
    },
    sftp::{
        DEFAULT_TIMEOUT, DeploymentCheckInputs, DeploymentCheckSettings, DeploymentInput,
        TransferCancel, deployment_evidence::EarlierEvidence,
        deployment_settings_bundle::ReviewedInputs, folder_check::Status, valid_deployment_timeout,
        valid_folder_comparison_root,
    },
};

mod evidence;
mod findings;
mod results;
pub(in crate::app) use findings::DeploymentVisit;
mod preflight;
pub(in crate::app) use preflight::verification_details;

pub(super) const MENU_LABEL: &str = "Check deployments…";
const LOAD_SETTINGS: &str = "Load settings…";
const SAVE_SETTINGS: &str = "Save settings…";
const VERIFY_INPUTS: &str = "Verify local inputs";
const RESTORE_PACKAGE: &str = "Restore settings package…";
const RESTORE_PACKAGE_HISTORY: &str = "Restore package from Diagnostics…";
const SAVE_PACKAGE: &str = "Save settings package…";

#[derive(Clone, Copy)]
pub enum Input {
    Baseline,
    Policy,
    EvidenceFolder,
    EvidenceZip,
    EarlierEvidence,
    LoadSettings,
    SaveSettings,
}

impl Input {
    fn label(self) -> &'static str {
        match self {
            Self::Baseline => "Choose baseline…",
            Self::Policy => "Choose policy…",
            Self::EvidenceFolder => evidence::FOLDER,
            Self::EvidenceZip => evidence::ZIP,
            Self::EarlierEvidence => evidence::EARLIER,
            Self::LoadSettings => LOAD_SETTINGS,
            Self::SaveSettings => SAVE_SETTINGS,
        }
    }

    fn purpose(self) -> file_picker::Purpose {
        match self {
            Self::Baseline => file_picker::Purpose::FolderReferenceArchive { save: false },
            Self::Policy => file_picker::Purpose::OpenFolderCheckPolicy,
            Self::EvidenceFolder => file_picker::Purpose::DeploymentEvidenceFolder,
            Self::EvidenceZip => file_picker::Purpose::SaveDeploymentEvidence,
            Self::EarlierEvidence => {
                file_picker::Purpose::OpenDeploymentComparison { after: false }
            }
            Self::LoadSettings => file_picker::Purpose::DeploymentSettings { save: false },
            Self::SaveSettings => file_picker::Purpose::DeploymentSettings { save: true },
        }
    }
}

pub enum PickedInput {
    Baseline(PathBuf),
    Policy(PathBuf),
    Evidence(evidence::Output),
    EarlierEvidence(PathBuf),
    Loaded(DeploymentCheckInputs),
    Saved(PathBuf, Option<DeploymentInput<EarlierEvidence>>),
}

pub enum Action {
    Open,
    Pick(u64, Input),
    Picked(u64, Result<Option<PickedInput>, String>),
    PickFromHistory(u64, diagnostics::DeploymentInput),
    Preflight(u64, preflight::Action),
    Root(u64, String),
    Timeout(u64, String),
    ClearEvidence(u64),
    ClearEarlierEvidence(u64),
    Run(u64),
    Cancel(u64),
    Finished(u64, Result<Completed, String>),
    ShowFindings(u64, NonZeroU64),
    Analyze(u64, Arc<()>, analysis::ReviewChoice),
    ResumeAnalysis(Arc<()>),
    BackToResults(u64),
    OpenEvidence(u64, NonZeroU64),
    OpenArchive(u64),
    OpenComparison(u64),
    Back(u64),
}

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    review: Option<Box<Review>>,
}

struct SettingsMenu(LocalSender<Message>);

#[derive(Clone)]
struct MenuInput {
    sender: LocalSender<Message>,
    id: TabId,
    revision: u64,
    enabled: bool,
    has_inputs: bool,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.revision, self.enabled, self.has_inputs)
            == (other.id, other.revision, other.enabled, other.has_inputs)
    }
}

impl Component for SettingsMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(input: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let MenuInput {
            id,
            revision,
            enabled,
            has_inputs,
            ..
        } = *input;
        title_tools::button("Deployment settings")
            .grid_column(1)
            .is_enabled(enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e713}")
                    .tooltip_with(title_tools::below("Deployment settings")),
            )
            .menu(Menu::new(
                [
                    MenuItem::item("load", LOAD_SETTINGS),
                    command_menu_item("save", SAVE_SETTINGS, has_inputs),
                    MenuItem::item("restore-package", RESTORE_PACKAGE),
                    MenuItem::item("restore-recent-package", RESTORE_PACKAGE_HISTORY),
                    command_menu_item("save-package", SAVE_PACKAGE, has_inputs),
                    command_menu_item("verify", VERIFY_INPUTS, has_inputs),
                ],
                self.0.callback(move |label: String| match label.as_str() {
                    LOAD_SETTINGS => message(id, Action::Pick(revision, Input::LoadSettings)),
                    SAVE_SETTINGS => message(id, Action::Pick(revision, Input::SaveSettings)),
                    RESTORE_PACKAGE | SAVE_PACKAGE => message(
                        id,
                        Action::Preflight(
                            revision,
                            preflight::Action::PickPackage(if label == SAVE_PACKAGE {
                                preflight::PackagePicker::Save
                            } else {
                                preflight::PackagePicker::Browse
                            }),
                        ),
                    ),
                    RESTORE_PACKAGE_HISTORY => message(
                        id,
                        Action::PickFromHistory(
                            revision,
                            diagnostics::DeploymentInput::SettingsPackage,
                        ),
                    ),
                    VERIFY_INPUTS => {
                        message(id, Action::Preflight(revision, preflight::Action::Verify))
                    }
                    _ => Message::ControlIdle,
                }),
            ))
    }
}

pub struct Completed {
    batch: SftpDeploymentBatch,
    archive: Option<Result<PathBuf, String>>,
    compared: Option<Result<Arc<CapturedComparison>, String>>,
}

struct Running {
    _stop: oneshot::Sender<()>,
    cancel: TransferCancel,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Review {
    members: Vec<SftpRosterMember>,
    root: String,
    timeout: String,
    baseline: Option<DeploymentInput<PathBuf>>,
    policy: Option<DeploymentInput<PathBuf>>,
    evidence: Option<evidence::Output>,
    earlier: Option<DeploymentInput<EarlierEvidence>>,
    picking: bool,
    running: Option<Running>,
    preflight: preflight::State,
    result: Option<Completed>,
    finding_pane: Option<NonZeroU64>,
    analysis: analysis::Offer,
    feedback: Option<String>,
}

impl Review {
    fn new(members: Vec<SftpRosterMember>) -> Self {
        Self {
            members,
            root: String::new(),
            timeout: DEFAULT_TIMEOUT.to_string(),
            baseline: None,
            policy: None,
            evidence: None,
            earlier: None,
            picking: false,
            running: None,
            preflight: preflight::State::default(),
            result: None,
            finding_pane: None,
            analysis: analysis::Offer::default(),
            feedback: None,
        }
    }

    fn busy(&self) -> bool {
        self.picking || self.running.is_some() || self.preflight.running()
    }

    fn editable(&self) -> bool {
        !self.busy() && self.finding_pane.is_none()
    }

    fn valid_root(&self) -> bool {
        valid_folder_comparison_root(&self.root)
    }

    fn timeout_seconds(&self) -> Option<u64> {
        self.timeout
            .trim()
            .parse()
            .ok()
            .filter(|&seconds| valid_deployment_timeout(seconds))
    }

    fn has_inputs(&self) -> bool {
        self.valid_root()
            && self.baseline.is_some()
            && self.policy.is_some()
            && self.timeout_seconds().is_some()
    }

    fn ready(&self) -> bool {
        self.editable() && self.members.len() <= SFTP_DEPLOYMENT_MAX_TARGETS && self.has_inputs()
    }

    fn settings(&self) -> Option<DeploymentCheckInputs> {
        if !self.valid_root() {
            return None;
        }
        Some(DeploymentCheckInputs {
            reference_file: self.baseline.clone()?,
            policy_file: self.policy.clone()?,
            current_root: self.root.clone(),
            earlier_evidence: self.earlier.clone(),
            timeout_seconds: self.timeout_seconds()?,
        })
    }

    fn clear_result(&mut self) {
        self.result = None;
        self.finding_pane = None;
        self.analysis.reset();
        self.feedback = None;
    }

    fn inputs_changed(&mut self) {
        self.clear_result();
        self.preflight = preflight::State::default();
    }

    fn apply_picked(&mut self, picked: PickedInput) {
        match picked {
            PickedInput::Saved(..) => {}
            PickedInput::Evidence(_) => self.clear_result(),
            _ => self.inputs_changed(),
        }
        match picked {
            PickedInput::Baseline(path) => self.baseline = Some(DeploymentInput::Selected(path)),
            PickedInput::Policy(path) => self.policy = Some(DeploymentInput::Selected(path)),
            PickedInput::Evidence(output) => self.evidence = Some(output),
            PickedInput::EarlierEvidence(path) => {
                self.earlier = Some(DeploymentInput::Selected(EarlierEvidence::Unpinned(path)))
            }
            PickedInput::Loaded(settings) => {
                self.baseline = Some(settings.reference_file);
                self.policy = Some(settings.policy_file);
                self.earlier = settings.earlier_evidence;
                self.root = settings.current_root;
                self.timeout = settings.timeout_seconds.to_string();
                self.feedback =
                    Some("Settings loaded. Review the hosts and inputs before running.".into());
            }
            PickedInput::Saved(path, earlier) => {
                if self.earlier != earlier {
                    self.preflight = preflight::State::default();
                }
                self.earlier = earlier;
                self.feedback = Some(format!("Saved settings  {}", path.display()));
            }
        }
    }

    fn row(&self, pane: NonZeroU64) -> Option<&SftpDeploymentTarget> {
        self.result.as_ref()?.row(pane)
    }

    fn hosts(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        self.members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                let pane = member.pane;
                let row = self.row(pane);
                let check = row.and_then(|row| row.check.as_ref());
                let status = if let Some(check) = check {
                    status_label(&check.status)
                } else if row.is_some() {
                    "Could not check"
                } else if member.connection_generation.is_none() {
                    "Disconnected"
                } else {
                    "Selected"
                };
                KeyedView::new(
                    member.pane.to_string(),
                    StackPanel::new().spacing(4.0).children((
                        text(format!("{} · {status}", member.label)),
                        row.map_or_else(View::empty, |_| {
                            let number = index + 1;
                            text(check.map_or_else(
                                || format!("Host {number}"),
                                |check| {
                                    format!(
                                        "Host {number} · Changed paths  {}",
                                        check.changed_path_count
                                    )
                                },
                            ))
                        }),
                        row.and_then(|row| row.error.as_deref())
                            .map_or_else(View::empty, text),
                        check.and_then(|check| check.findings.as_ref()).map_or_else(
                            View::empty,
                            |_| {
                                Button::new()
                                    .automation_name(format!(
                                        "Review findings for {}",
                                        member.label
                                    ))
                                    .on_click(ctx.callback(move |_| {
                                        message(id, Action::ShowFindings(revision, pane))
                                    }))
                                    .content("Review findings")
                            },
                        ),
                    )),
                )
            })
            .collect()
    }
}

impl Completed {
    fn row(&self, pane: NonZeroU64) -> Option<&SftpDeploymentTarget> {
        self.batch.targets.iter().find(|row| row.pane == pane)
    }

    fn evidence_actions(
        &self,
        id: TabId,
        revision: u64,
        offer: Option<&analysis::Offer>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let analyze = offer.map_or_else(View::empty, |offer| {
            offer.actions(
                "Analyze results…",
                move |ticket, choice| message(id, Action::Analyze(revision, ticket, choice)),
                ctx,
            )
        });

        let archive = match self.archive.as_ref() {
            Some(Ok(_)) => Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| message(id, Action::OpenArchive(revision))))
                .content("Open evidence ZIP"),
            Some(Err(error)) => text(format!("Could not save the evidence ZIP. {error}")),
            None => View::empty(),
        };
        let (comparison, summary) = match self.compared.as_ref() {
            Some(Ok(source)) => (
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| message(id, Action::OpenComparison(revision))))
                    .content("Review deployment comparison"),
                text(source.opened.comparison.regression_gate.to_string()),
            ),
            Some(Err(error)) => (
                View::empty(),
                text(format!(
                    "Could not compare with the earlier run. {}",
                    w11term::diagnostic_text::safe_text(error)
                )),
            ),
            None => (View::empty(), View::empty()),
        };
        StackPanel::new().spacing(4.0).children((
            summary,
            StackPanel::new()
                .orientation(if offer.is_some_and(analysis::Offer::has_feedback) {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                })
                .spacing(8.0)
                .children((analyze, archive, comparison)),
        ))
    }
}

fn text(value: impl Into<String>) -> View {
    TextBlock::new()
        .text(value.into())
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

fn status_label(status: &Status) -> &'static str {
    match status {
        Status::Passed => "Passed",
        Status::Exceeded => "Policy exceeded",
        Status::Inconclusive => "Inconclusive",
    }
}

fn message(id: TabId, action: Action) -> Message {
    Message::HostGroup(super::Action::Deployment(id, action))
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.review.is_some()
    }

    fn review_mut(&mut self, revision: u64) -> Option<&mut Review> {
        if self.revision == revision {
            self.review.as_deref_mut()
        } else {
            None
        }
    }

    fn cancel(&mut self, revision: u64) {
        let Some(review) = self.review_mut(revision) else {
            return;
        };
        let Some(running) = review.running.take() else {
            return;
        };
        drop(running);
        review.feedback = Some("Deployment check cancelled.".into());
        // A delayed completion from this run must not consume a subsequent run's handles.
        self.revision += 1;
    }

    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let review = self.review.as_ref()?;
        let revision = self.revision;
        let running = review.running.is_some();
        if let Some(pane) = review.finding_pane
            && let Some(result) = &review.result
            && let Some(member) = review.members.iter().find(|member| member.pane == pane)
            && let Some(row) = review.row(pane)
            && let Some(view) = findings::view(
                id,
                revision,
                &result.batch.policy,
                member,
                row,
                &review.analysis,
                ctx,
            )
        {
            return Some(view);
        }
        let enabled = !review.busy();
        let path_field = |input: Input, path: Option<&Path>, prompt| {
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| message(id, Action::Pick(revision, input))))
                        .content(input.label()),
                    TextBlock::new()
                        .grid_column(1)
                        .text(path.map_or_else(
                            || String::from(prompt),
                            |path| path.display().to_string(),
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ))
        };
        let feedback = if running {
            "Checking deployments…"
        } else if let Some(feedback) = &review.feedback {
            feedback
        } else if review.members.len() > SFTP_DEPLOYMENT_MAX_TARGETS {
            "Return to the roster and check up to 16 hosts."
        } else if !review.root.is_empty() && !review.valid_root() {
            "Enter a canonical absolute SFTP folder path."
        } else if review.timeout_seconds().is_none() {
            "Enter a timeout from 1 to 3600 seconds."
        } else if let Some(result) = &review.result {
            match result.batch.status {
                Status::Passed => "Deployment check passed",
                Status::Exceeded => "Deployment policy exceeded",
                Status::Inconclusive => "Deployment check inconclusive",
            }
        } else {
            ""
        };
        Some(
            Grid::new()
                .margin(16.0)
                .row_spacing(12.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    StackPanel::new().spacing(8.0).children((
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new().font_size(24.0).text("Check deployments"),
                                View::component::<SettingsMenu>(MenuInput {
                                    sender: ctx.sender(),
                                    id,
                                    revision,
                                    enabled,
                                    has_inputs: review.has_inputs(),
                                }),
                            )),
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                StackPanel::new().spacing(4.0).children((
                                    text("Remote folder on each host"),
                                    TextBox::new()
                                        .automation_name("Deployment remote folder")
                                        .placeholder_text("/opt/releases/current")
                                        .is_enabled(enabled)
                                        .text(&review.root)
                                        .on_text_changed(ctx.callback(move |root| {
                                            message(id, Action::Root(revision, root))
                                        })),
                                )),
                                StackPanel::new().grid_column(1).spacing(4.0).children((
                                    text("Timeout (seconds)"),
                                    TextBox::new()
                                        .automation_name("Deployment timeout")
                                        .is_enabled(enabled)
                                        .text(&review.timeout)
                                        .on_text_changed(ctx.callback(move |timeout| {
                                            message(id, Action::Timeout(revision, timeout))
                                        })),
                                )),
                            )),
                        path_field(
                            Input::Baseline,
                            review
                                .baseline
                                .as_ref()
                                .map(|input| input.value().as_path()),
                            "Saved SFTP baseline",
                        ),
                        path_field(
                            Input::Policy,
                            review.policy.as_ref().map(|input| input.value().as_path()),
                            "Saved deployment policy",
                        ),
                        evidence::field(
                            review.evidence.as_ref(),
                            review.earlier.as_ref().map(|input| input.value().path()),
                            id,
                            revision,
                            enabled,
                            ctx,
                        ),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .style(ButtonStyle::Accent)
                                    .is_enabled(review.ready())
                                    .on_click(
                                        ctx.callback(move |_| message(id, Action::Run(revision))),
                                    )
                                    .content("Run deployment check"),
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        message(
                                            id,
                                            if running {
                                                Action::Cancel(revision)
                                            } else {
                                                Action::Back(revision)
                                            },
                                        )
                                    }))
                                    .content(if running {
                                        "Cancel check"
                                    } else {
                                        "Back to host group"
                                    }),
                            )),
                        if feedback.is_empty() {
                            View::empty()
                        } else {
                            text(feedback)
                        },
                        review.preflight.view(id, revision, ctx),
                        review.result.as_ref().map_or_else(View::empty, |result| {
                            result.evidence_actions(
                                id,
                                revision,
                                enabled.then_some(&review.analysis),
                                ctx,
                            )
                        }),
                    )),
                    ScrollViewer::new().grid_row(1).content(
                        StackPanel::new()
                            .spacing(10.0)
                            .keyed_children(review.hosts(id, revision, ctx)),
                    ),
                )),
        )
    }
}

impl TerminalApp {
    pub(super) fn handle_host_group_deployment(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open => {
                if self.host_group_command_target() != Some(id) {
                    return;
                }
                let Ok(snapshot) = self.control_sftp_deployment_roster(id) else {
                    return;
                };
                if !snapshot.members.is_empty()
                    && let Some(page) = self.host_group_mut(id)
                {
                    page.deployment.revision += 1;
                    page.deployment.review = Some(Box::new(Review::new(snapshot.members)));
                }
            }
            Action::Pick(revision, input) => self.pick_deployment_input(id, revision, input, ctx),
            Action::Preflight(revision, action) => {
                self.handle_deployment_preflight(id, revision, action, ctx);
            }
            Action::PickFromHistory(revision, input) => {
                if self.picker.is_none() && self.editable_deployment_review(id, revision).is_some()
                {
                    self.open_saved_diagnostics_picker(
                        command_palette::Search::DeploymentInput(id, revision, input),
                        ctx,
                    );
                }
            }
            Action::Picked(revision, result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && review.picking
                {
                    review.picking = false;
                    match result {
                        Ok(Some(picked)) => review.apply_picked(picked),
                        Ok(None) => {}
                        Err(error) => review.feedback = Some(error),
                    }
                }
            }
            Action::Root(revision, root) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && !review.busy()
                    && review.root != root
                {
                    review.root = root;
                    review.inputs_changed();
                }
            }
            Action::Timeout(revision, timeout) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && !review.busy()
                    && review.timeout != timeout
                {
                    review.timeout = timeout;
                    review.inputs_changed();
                }
            }
            Action::ClearEvidence(revision) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && !review.busy()
                {
                    review.evidence = None;
                    review.clear_result();
                }
            }
            Action::ClearEarlierEvidence(revision) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && !review.busy()
                {
                    review.earlier = None;
                    review.inputs_changed();
                }
            }
            Action::Run(revision) => self.run_host_group_deployment(id, revision, ctx),
            Action::Cancel(revision) => {
                if let Some(page) = self.host_group_mut(id) {
                    page.deployment.cancel(revision);
                }
            }
            Action::Finished(revision, result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && review.running.take().is_some()
                {
                    match result {
                        Ok(batch) => {
                            let archive = batch
                                .archive
                                .as_ref()
                                .and_then(|archive| archive.as_ref().ok())
                                .cloned();
                            review.result = Some(batch);
                            if let Some(path) = archive {
                                self.remember_diagnostic(
                                    w11term::diagnostic_history::Kind::DeploymentEvidence,
                                    [path],
                                    ctx,
                                );
                            }
                        }
                        Err(error) => review.feedback = Some(error),
                    }
                }
            }
            Action::ShowFindings(revision, pane) => {
                if let Some(review) = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                    && !review.busy()
                    && review
                        .row(pane)
                        .and_then(|row| row.check.as_ref())
                        .is_some_and(|check| check.findings.is_some())
                {
                    review.analysis.reset();
                    review.finding_pane = Some(pane);
                }
            }
            Action::Analyze(revision, ticket, choice) => {
                self.analyze_deployment_check(id, revision, &ticket, choice, ctx);
            }
            Action::ResumeAnalysis(ticket) => {
                if matches!(self.toolbar_back(), Some(Message::HostGroup(super::Action::Deployment(tab, Action::ResumeAnalysis(current)))) if tab == id && Arc::ptr_eq(&ticket, &current))
                    && self.tabs.select(id)
                {
                    self.sync_selection(ctx);
                    self.activate(ctx);
                }
            }
            Action::BackToResults(revision) => {
                if let Some(review) = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                {
                    review.analysis.reset();
                    review.finding_pane = None;
                }
            }
            Action::OpenEvidence(revision, pane) => {
                let path = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                    .filter(|review| review.finding_pane == Some(pane))
                    .and_then(|review| review.row(pane))
                    .and_then(|row| row.report_path.clone());
                if let Some(path) = path {
                    self.open_saved_deployment_evidence(path, ctx);
                }
            }
            Action::OpenArchive(revision) => {
                let path = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                    .and_then(|review| review.result.as_ref())
                    .and_then(|result| result.archive.as_ref())
                    .and_then(|archive| archive.as_ref().ok())
                    .cloned();
                if let Some(path) = path {
                    self.open_deployment_bundle_from_path(path, ctx);
                }
            }
            Action::OpenComparison(revision) => {
                let source = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                    .and_then(|review| review.result.as_ref())
                    .and_then(|result| result.compared.as_ref())
                    .and_then(|result| result.as_ref().ok())
                    .cloned();
                if let Some(source) = source {
                    self.open_captured_deployment_comparison(source, ctx);
                }
            }
            Action::Back(revision) => {
                if let Some(page) = self.host_group_mut(id)
                    && page.deployment.revision == revision
                {
                    page.deployment.review = None;
                }
            }
        }
    }

    fn deployment_review(&mut self, id: TabId, revision: u64) -> Option<&mut Review> {
        self.host_group_by_id_mut(id)?
            .deployment
            .review_mut(revision)
    }

    fn editable_deployment_review(&mut self, id: TabId, revision: u64) -> Option<&mut Review> {
        if self.tabs.active_id() != Some(id) {
            return None;
        }
        self.deployment_review(id, revision)
            .filter(|review| review.editable())
    }

    pub(in crate::app) fn deployment_package_review_target(&self) -> Option<(TabId, u64)> {
        let id = self.tabs.active_id()?;
        let Page::HostGroup(group) = &self.tabs.get(id)?.page else {
            return None;
        };
        let deployment = &group.deployment;
        deployment
            .review
            .as_deref()
            .filter(|review| review.editable())?;
        Some((id, deployment.revision))
    }

    pub(in crate::app) fn apply_earlier_deployment(
        &mut self,
        id: TabId,
        revision: u64,
        path: PathBuf,
    ) {
        if let Some(review) = self.editable_deployment_review(id, revision) {
            review.apply_picked(PickedInput::EarlierEvidence(path));
        }
    }

    pub(in crate::app) fn restore_deployment_package(
        &mut self,
        id: TabId,
        revision: u64,
        path: PathBuf,
        reviewed: Option<ReviewedInputs>,
        ctx: &ComponentContext<Self>,
    ) {
        self.handle_deployment_preflight(
            id,
            revision,
            preflight::Action::PickPackage(preflight::PackagePicker::Restore {
                source: path,
                reviewed,
            }),
            ctx,
        );
    }

    fn pick_deployment_input(
        &mut self,
        id: TabId,
        revision: u64,
        input: Input,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let owner = self.keyboard.hwnd();
        let Some(review) = self
            .deployment_review(id, revision)
            .filter(|review| !review.busy())
        else {
            return;
        };
        let Some(owner) = owner else {
            review.feedback = Some("The window is unavailable.".into());
            return;
        };
        let owner = owner.0 as usize;
        let settings = if matches!(input, Input::SaveSettings) {
            let Some(settings) = review.settings() else {
                return;
            };
            Some(settings)
        } else {
            None
        };
        review.picking = true;
        let finished = move |result| message(id, Action::Picked(revision, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                let picked = (|| -> anyhow::Result<Option<PickedInput>> {
                    let Some(file) = file_picker::pick(owner, input.purpose())? else {
                        return Ok(None);
                    };
                    let picked = match input {
                        Input::Baseline => PickedInput::Baseline(file.path),
                        Input::Policy => PickedInput::Policy(file.path),
                        Input::EvidenceFolder => {
                            PickedInput::Evidence(evidence::Output::Folder(file.path))
                        }
                        Input::EvidenceZip => {
                            PickedInput::Evidence(evidence::Output::Zip(file.path))
                        }
                        Input::EarlierEvidence => PickedInput::EarlierEvidence(file.path),
                        Input::LoadSettings => PickedInput::Loaded(
                            DeploymentCheckSettings::load(&file.path)?.into_inputs(true),
                        ),
                        Input::SaveSettings => {
                            let earlier = settings
                                .context("Choose deployment inputs to save")?
                                .save(&file.path)?;
                            PickedInput::Saved(file.path, earlier)
                        }
                    };
                    Ok(Some(picked))
                })();
                finished(picked.map_err(|error| format!("{error:#}")))
            },
            finished(Err("The file picker is unavailable.".into())),
        );
    }

    fn run_host_group_deployment(
        &mut self,
        id: TabId,
        revision: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let snapshot = self.control_sftp_deployment_roster(id);
        let registry = self.registry.clone();
        let Some(review) = self
            .deployment_review(id, revision)
            .filter(|review| review.ready())
        else {
            return;
        };
        let Some(snapshot) = snapshot
            .ok()
            .filter(|snapshot| snapshot.members == review.members)
        else {
            review.feedback = Some(
                "The roster or SSH connections changed. Return to the host group and review again."
                    .into(),
            );
            return;
        };
        let Some(settings) = review.settings() else {
            return;
        };
        let evidence = review.evidence.clone();
        let (stop, stopped) = oneshot::channel();
        let cancel = TransferCancel::default();
        review.clear_result();
        review.running = Some(Running {
            _stop: stop,
            cancel: cancel.clone(),
        });
        let finished = move |result| message(id, Action::Finished(revision, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<Completed> {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build()?;
                    let evidence =
                        evidence::Prepared::new(evidence, settings.earlier_evidence, &cancel)?;
                    let directory = evidence.directory();
                    let batch = runtime.block_on(async move {
                        tokio::select! {
                            biased;
                            _ = stopped => anyhow::bail!("The deployment check was cancelled"),
                            result = registry.check_selected_sftp_deployments(
                                settings.reference_file,
                                settings.policy_file,
                                snapshot.members,
                                settings.current_root,
                                settings.timeout_seconds,
                                directory,
                            ) => result,
                        }
                    })?;
                    Ok(evidence.finish(batch, &snapshot.label, &cancel))
                })();
                finished(result.map_err(|error| format!("{error:#}")))
            },
            finished(Err("The deployment worker is unavailable.".into())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_keeps_deployment_review_and_retires_the_running_revision() {
        let mut review = Review::new(Vec::new());
        review.apply_picked(PickedInput::Loaded(
            DeploymentCheckSettings {
                reference_file: PathBuf::from("baseline.w11folder"),
                policy_file: PathBuf::from("policy.json"),
                current_root: "/deployment".into(),
                earlier_evidence: Some(EarlierEvidence::Unpinned(PathBuf::from("previous.zip"))),
                timeout_seconds: 90,
            }
            .into_inputs(true),
        ));
        let destination = PathBuf::from("next.zip");
        review.evidence = Some(evidence::Output::Zip(destination.clone()));
        review.preflight = preflight::State::Finished {
            kind: preflight::Kind::Verify,
            result: Err("Missing local input".into()),
            expanded: true,
        };
        let inputs = review.settings().unwrap();
        let (stop, mut stopped) = oneshot::channel();
        let cancel = TransferCancel::default();
        review.running = Some(Running {
            _stop: stop,
            cancel: cancel.clone(),
        });
        let mut state = State {
            revision: 4,
            review: Some(Box::new(review)),
        };

        state.cancel(3);
        assert!(!cancel.is_cancelled());
        state.cancel(4);
        assert!(cancel.is_cancelled());
        assert!(matches!(
            stopped.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(state.review_mut(4).is_none());
        let review = state.review_mut(5).unwrap();
        assert!(review.editable());
        assert!(review.ready());
        assert_eq!(
            review.feedback.as_deref(),
            Some("Deployment check cancelled.")
        );
        let retained = review.settings().unwrap();
        assert_eq!(retained.current_root, inputs.current_root);
        assert_eq!(retained.timeout_seconds, inputs.timeout_seconds);
        assert_eq!(retained.reference_file, inputs.reference_file);
        assert_eq!(retained.policy_file, inputs.policy_file);
        assert_eq!(retained.earlier_evidence, inputs.earlier_evidence);
        assert!(
            matches!(review.evidence.as_ref(), Some(evidence::Output::Zip(path)) if path == &destination)
        );
        assert!(
            matches!(&review.preflight, preflight::State::Finished { result: Err(error), expanded: true, .. } if error == "Missing local input")
        );

        state.cancel(5);
        let retry_cancel = TransferCancel::default();
        let (stop, _stopped) = oneshot::channel();
        state.review_mut(5).unwrap().running = Some(Running {
            _stop: stop,
            cancel: retry_cancel.clone(),
        });
        assert!(state.review_mut(4).is_none());
        assert!(state.review_mut(5).unwrap().running.is_some());
        assert!(!retry_cancel.is_cancelled());
    }

    #[test]
    fn deployment_review_keeps_loaded_input_provenance_on_selection_and_save() {
        let baseline = PathBuf::from("baseline.w11folder");
        let earlier_path = PathBuf::from("earlier deployment.zip");
        let earlier = EarlierEvidence::Unpinned(earlier_path.clone());
        let loaded = DeploymentCheckSettings {
            reference_file: baseline.clone(),
            policy_file: PathBuf::from("saved policy.json"),
            current_root: "/deployment".into(),
            earlier_evidence: Some(earlier.clone()),
            timeout_seconds: DEFAULT_TIMEOUT,
        };
        let mut review = Review::new(Vec::new());
        review.apply_picked(PickedInput::Loaded(loaded.into_inputs(true)));
        let selected_policy = PathBuf::from("replacement policy.json");
        review.apply_picked(PickedInput::Policy(selected_policy.clone()));

        let inputs = review.settings().unwrap();
        assert_eq!(inputs.reference_file, DeploymentInput::Referenced(baseline));
        assert_eq!(
            inputs.policy_file,
            DeploymentInput::Selected(selected_policy)
        );
        assert_eq!(
            inputs.earlier_evidence,
            Some(DeploymentInput::Referenced(earlier.clone()))
        );

        let repinned = DeploymentInput::Referenced(EarlierEvidence::Pinned {
            path: earlier_path.clone(),
            sha256: "a".repeat(64),
        });
        review.apply_picked(PickedInput::Saved(
            PathBuf::from("saved settings.json"),
            Some(repinned.clone()),
        ));
        let saved = review.settings().unwrap();
        assert_eq!(saved.reference_file, inputs.reference_file);
        assert_eq!(saved.policy_file, inputs.policy_file);
        assert_eq!(saved.earlier_evidence, Some(repinned));

        review.apply_picked(PickedInput::EarlierEvidence(earlier_path));
        let inputs = review.settings().unwrap();
        assert!(inputs.reference_file.is_referenced());
        assert_eq!(
            inputs.earlier_evidence,
            Some(DeploymentInput::Selected(earlier))
        );
    }
}
