use super::*;
use std::{num::NonZeroU64, path::PathBuf};
use w11term::{
    control::{
        SFTP_DEPLOYMENT_MAX_TARGETS, SftpDeploymentBatch, SftpDeploymentTarget, SftpRosterMember,
    },
    sftp::{DEFAULT_TIMEOUT, folder_check::Status, valid_comparison_file_path},
};

mod findings;

pub(super) const MENU_LABEL: &str = "Check deployments…";

#[derive(Clone, Copy)]
pub enum Input {
    Baseline,
    Policy,
    Evidence,
}

impl Input {
    fn label(self) -> &'static str {
        match self {
            Self::Baseline => "Choose baseline…",
            Self::Policy => "Choose policy…",
            Self::Evidence => "Choose evidence folder…",
        }
    }

    fn purpose(self) -> file_picker::Purpose {
        match self {
            Self::Baseline => file_picker::Purpose::FolderReferenceArchive { save: false },
            Self::Policy => file_picker::Purpose::OpenFolderCheckPolicy,
            Self::Evidence => file_picker::Purpose::DeploymentEvidenceFolder,
        }
    }
}

pub enum Action {
    Open,
    Pick(u64, Input),
    Picked(u64, Input, Result<Option<PathBuf>, String>),
    Root(u64, String),
    ClearEvidence(u64),
    Run(u64),
    Finished(u64, Result<SftpDeploymentBatch, String>),
    ShowFindings(u64, NonZeroU64),
    BackToResults(u64),
    OpenEvidence(u64, NonZeroU64),
    Back(u64),
}

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    review: Option<Box<Review>>,
}

struct Review {
    members: Vec<SftpRosterMember>,
    root: String,
    baseline: Option<PathBuf>,
    policy: Option<PathBuf>,
    evidence: Option<PathBuf>,
    picking: bool,
    running: Option<oneshot::Sender<()>>,
    result: Option<SftpDeploymentBatch>,
    finding_pane: Option<NonZeroU64>,
    error: Option<String>,
}

impl Review {
    fn new(members: Vec<SftpRosterMember>) -> Self {
        Self {
            members,
            root: String::new(),
            baseline: None,
            policy: None,
            evidence: None,
            picking: false,
            running: None,
            result: None,
            finding_pane: None,
            error: None,
        }
    }

    fn busy(&self) -> bool {
        self.picking || self.running.is_some()
    }

    fn valid_root(&self) -> bool {
        self.root
            .strip_prefix('/')
            .is_some_and(|relative| relative.is_empty() || valid_comparison_file_path(relative))
    }

    fn ready(&self) -> bool {
        !self.busy()
            && self.members.len() <= SFTP_DEPLOYMENT_MAX_TARGETS
            && self.valid_root()
            && self.baseline.is_some()
            && self.policy.is_some()
    }

    fn clear_result(&mut self) {
        self.result = None;
        self.finding_pane = None;
        self.error = None;
    }

    fn selected_path(&mut self, input: Input) -> &mut Option<PathBuf> {
        match input {
            Input::Baseline => &mut self.baseline,
            Input::Policy => &mut self.policy,
            Input::Evidence => &mut self.evidence,
        }
    }

    fn row(&self, pane: NonZeroU64) -> Option<&SftpDeploymentTarget> {
        self.result
            .as_ref()?
            .targets
            .iter()
            .find(|row| row.pane == pane)
    }

    fn hosts(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        self.members
            .iter()
            .map(|member| {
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
                        check.map_or_else(View::empty, |check| {
                            text(format!("Changed paths  {}", check.changed_path_count))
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

    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let review = self.review.as_ref()?;
        let revision = self.revision;
        if let Some(pane) = review.finding_pane
            && let Some(batch) = &review.result
            && let Some(member) = review.members.iter().find(|member| member.pane == pane)
            && let Some(row) = review.row(pane)
            && let Some(view) = findings::view(id, revision, &batch.policy, member, row, ctx)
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
        let feedback = if review.running.is_some() {
            "Checking deployments over SFTP…"
        } else if let Some(error) = &review.error {
            error
        } else if review.members.len() > SFTP_DEPLOYMENT_MAX_TARGETS {
            "Return to the roster and check up to 16 hosts."
        } else if !review.root.is_empty() && !review.valid_root() {
            "Enter a canonical absolute SFTP folder path."
        } else if let Some(result) = &review.result {
            match result.status {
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
                        TextBlock::new().font_size(24.0).text("Check deployments"),
                        text("Remote folder on each host"),
                        TextBox::new()
                            .automation_name("Deployment remote folder")
                            .placeholder_text("/opt/releases/current")
                            .is_enabled(enabled)
                            .text(&review.root)
                            .on_text_changed(
                                ctx.callback(move |root| message(id, Action::Root(revision, root))),
                            ),
                        path_field(
                            Input::Baseline,
                            review.baseline.as_deref(),
                            "Saved SFTP baseline",
                        ),
                        path_field(
                            Input::Policy,
                            review.policy.as_deref(),
                            "Saved deployment policy",
                        ),
                        path_field(
                            Input::Evidence,
                            review.evidence.as_deref(),
                            "Optional local evidence",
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
                                    .on_click(
                                        ctx.callback(move |_| message(id, Action::Back(revision))),
                                    )
                                    .content(if review.running.is_some() {
                                        "Cancel check"
                                    } else {
                                        "Back to host group"
                                    }),
                                if review.evidence.is_some() {
                                    Button::new()
                                        .is_enabled(enabled)
                                        .on_click(ctx.callback(move |_| {
                                            message(id, Action::ClearEvidence(revision))
                                        }))
                                        .content("Clear evidence folder")
                                } else {
                                    View::empty()
                                },
                            )),
                        if feedback.is_empty() {
                            View::empty()
                        } else {
                            text(feedback)
                        },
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
            Action::Picked(revision, input, result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && review.picking
                {
                    review.picking = false;
                    match result {
                        Ok(Some(path)) => {
                            *review.selected_path(input) = Some(path);
                            review.clear_result();
                        }
                        Ok(None) => {}
                        Err(error) => review.error = Some(error),
                    }
                }
            }
            Action::Root(revision, root) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && !review.busy()
                    && review.root != root
                {
                    review.root = root;
                    review.clear_result();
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
            Action::Run(revision) => self.run_host_group_deployment(id, revision, ctx),
            Action::Finished(revision, result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && review.running.take().is_some()
                {
                    match result {
                        Ok(batch) => review.result = Some(batch),
                        Err(error) => review.error = Some(error),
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
                    review.finding_pane = Some(pane);
                }
            }
            Action::BackToResults(revision) => {
                if let Some(review) = self
                    .host_group_mut(id)
                    .and_then(|page| page.deployment.review_mut(revision))
                {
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
            review.error = Some("The window is unavailable.".into());
            return;
        };
        let owner = owner.0 as usize;
        review.picking = true;
        let finished = move |result| message(id, Action::Picked(revision, input, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                finished(
                    file_picker::pick(owner, input.purpose())
                        .map(|file| file.map(|file| file.path))
                        .map_err(|error| format!("{error:#}")),
                )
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
        if !snapshot.is_ok_and(|snapshot| snapshot.members == review.members) {
            review.error = Some(
                "The roster or SSH connections changed. Return to the host group and review again."
                    .into(),
            );
            return;
        }
        let (Some(baseline), Some(policy)) = (review.baseline.clone(), review.policy.clone())
        else {
            return;
        };
        let members = review.members.clone();
        let root = review.root.clone();
        let evidence = review.evidence.clone();
        let (stop, stopped) = oneshot::channel();
        review.clear_result();
        review.running = Some(stop);
        let finished = move |result| message(id, Action::Finished(revision, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<SftpDeploymentBatch> {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build()?;
                    runtime.block_on(async move {
                        tokio::select! {
                            biased;
                            _ = stopped => anyhow::bail!("The deployment check was cancelled"),
                            result = registry.check_selected_sftp_deployments(
                                baseline,
                                policy,
                                members,
                                root,
                                DEFAULT_TIMEOUT,
                                evidence,
                            ) => result,
                        }
                    })
                })();
                finished(result.map_err(|error| format!("{error:#}")))
            },
            finished(Err("The deployment worker is unavailable.".into())),
        );
    }
}
