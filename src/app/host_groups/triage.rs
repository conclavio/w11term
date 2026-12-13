use super::*;
use anyhow::{Context, Result, ensure};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use w11term::{
    control::{
        LinuxTriageBatchReceipt, LinuxTriageTarget, validate_linux_triage_endpoints,
        validate_linux_triage_targets,
    },
    diagnostic_history::{Artifact, Kind},
    diagnostic_text::{safe_text, ssh_endpoint},
    ssh::{TriageBatchOutcome, TriageBatchStatus},
};

pub(super) const MENU_LABEL: &str = "Collect Linux triage…";
const STALE: &str =
    "The checked hosts or their SSH connections changed. Return to the roster and review again.";

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    parent: Option<PathBuf>,
    review: Option<Box<Review>>,
}

pub enum Action {
    Open(BTreeSet<u64>),
    Back(u64),
    EditName(u64, String),
    PickParent(u64),
    Picked(u64, Result<Option<PathBuf>, String>),
    Run(u64),
    Cancel(u64),
    Finished(u64, Result<LinuxTriageBatchReceipt, String>),
    OpenBatch(u64),
}

#[derive(Eq, PartialEq)]
struct Member {
    target: LinuxTriageTarget,
    endpoint: String,
    host_key: String,
}

struct Review {
    members: Vec<Member>,
    name: String,
    phase: Phase,
    feedback: Option<String>,
}

enum Phase {
    Draft,
    Picking,
    Collecting(Option<oneshot::Sender<()>>),
    Stale,
    Saved(LinuxTriageBatchReceipt),
}

impl Phase {
    fn can_return(&self) -> bool {
        !matches!(self, Self::Picking | Self::Collecting(_))
    }
}

impl State {
    fn begin(&mut self, members: Result<Vec<Member>>) {
        self.revision = self.revision.wrapping_add(1);
        let (members, phase, feedback) = match members {
            Ok(members) => (members, Phase::Draft, None),
            Err(error) => (Vec::new(), Phase::Stale, Some(format!("{error:#}"))),
        };
        self.review = Some(Box::new(Review {
            members,
            name: chrono::Local::now()
                .format("linux-triage-%Y%m%d-%H%M%S")
                .to_string(),
            phase,
            feedback,
        }));
    }

    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let review = self.review.as_ref()?;
        let revision = self.revision;
        let button = |label: &str, enabled, action: fn(u64) -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(id, action(revision))))
                .content(label)
        };
        let mut rows = Vec::new();
        if let Phase::Saved(receipt) = &review.phase {
            let status = match receipt.outcome {
                TriageBatchOutcome::Complete => "Complete",
                TriageBatchOutcome::Partial => "Partial",
                TriageBatchOutcome::Failed => "Failed",
            };
            let collected = receipt
                .targets
                .iter()
                .filter(|row| matches!(row.status, TriageBatchStatus::Collected { .. }))
                .count();
            rows.extend([
                KeyedView::new(
                    "summary",
                    text(format!(
                        "{status} · {collected} of {} reports collected",
                        receipt.targets.len()
                    )),
                ),
                KeyedView::new("path", text(safe_text(&receipt.path.to_string_lossy()))),
                KeyedView::new(
                    "open-batch",
                    button("Open saved batch", true, Action::OpenBatch),
                ),
            ]);
        } else if !review.members.is_empty() {
            rows.push(KeyedView::new(
                "recipe",
                text("Collect the 60-second Linux checklist in separate SSH channels."),
            ));
            for member in &review.members {
                rows.push(KeyedView::new(
                    format!("host-{}", member.target.pane),
                    StackPanel::new().spacing(3.0).children((
                        text(member.endpoint.clone()),
                        text(format!("Host key {}", member.host_key)),
                    )),
                ));
            }
            let draft = matches!(review.phase, Phase::Draft);
            let choosing = matches!(review.phase, Phase::Picking);
            if draft || choosing {
                let destination = review.destination(self.parent.as_deref());
                let ready = matches!(&destination, Ok(Some(_))) && draft;
                let path = match destination {
                    Ok(Some(path)) => safe_text(&path.to_string_lossy()),
                    Ok(None) => "Choose an existing parent for the new batch folder.".into(),
                    Err(error) => format!("{error:#}"),
                };
                rows.extend([
                    KeyedView::new(
                        "folder-picker",
                        button("Choose output parent…", draft, Action::PickParent),
                    ),
                    KeyedView::new(
                        "folder-name",
                        StackPanel::new().spacing(3.0).children((
                            text("New folder name"),
                            TextBox::new()
                                .automation_name("Triage output folder name")
                                .is_enabled(draft)
                                .text(&review.name)
                                .on_text_changed(ctx.callback(move |name| {
                                    message(id, Action::EditName(revision, name))
                                })),
                        )),
                    ),
                    KeyedView::new("destination", text(path)),
                    KeyedView::new("run", button("Run triage", ready, Action::Run)),
                ]);
            }
            if let Phase::Collecting(stop) = &review.phase {
                rows.extend([
                    KeyedView::new(
                        "progress",
                        text(if stop.is_some() {
                            "Collecting Linux triage…"
                        } else {
                            "Cancellation requested…"
                        }),
                    ),
                    KeyedView::new(
                        "cancel",
                        button("Cancel collection", stop.is_some(), Action::Cancel),
                    ),
                ]);
            }
        }
        if let Some(feedback) = &review.feedback {
            rows.push(KeyedView::new("feedback", text(safe_text(feedback))));
        }
        Some(
            Grid::new()
                .margin(16.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .row_spacing(12.0)
                .children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new().font_size(24.0).text("Review Linux triage"),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(review.phase.can_return())
                                .on_click(
                                    ctx.callback(move |_| message(id, Action::Back(revision))),
                                )
                                .content("Back to roster"),
                        )),
                    ScrollViewer::new()
                        .grid_row(1)
                        .content(StackPanel::new().spacing(8.0).keyed_children(rows)),
                )),
        )
    }
}

impl Review {
    fn destination(&self, parent: Option<&Path>) -> Result<Option<PathBuf>> {
        parent
            .map(|path| triage_path::output_directory(path, &self.name))
            .transpose()
    }
}

fn text(text: impl Into<String>) -> View {
    TextBlock::new()
        .text(text.into())
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

fn message(id: TabId, action: Action) -> Message {
    Message::HostGroup(super::Action::Triage(id, action))
}

impl TerminalApp {
    fn reviewed_triage_hosts(
        &self,
        id: TabId,
        expected: Option<&BTreeSet<u64>>,
    ) -> Result<Vec<Member>> {
        let Page::HostGroup(group) = &self.tabs.get(id).context("The SSH group closed")?.page
        else {
            anyhow::bail!("The SSH group closed");
        };
        let roster = self.host_group_targets();
        let mut checked: Vec<_> = group
            .shown(&roster)
            .filter(|host| group.selected.contains(&host.pane))
            .collect();
        ensure!(
            expected.is_none_or(|expected| checked
                .iter()
                .map(|host| host.pane)
                .collect::<BTreeSet<_>>()
                == *expected),
            "{STALE}"
        );
        ensure!(
            (2..=4).contains(&checked.len()),
            "Check two to four shown, connected SSH hosts"
        );
        group.sort_shown(&mut checked);
        let mut plans = Vec::with_capacity(checked.len());
        let mut members = Vec::with_capacity(checked.len());
        for host in checked {
            let session = self
                .direct_ssh_session(host.pane)
                .context("The checked SSH pane closed")?;
            let plan = session
                .triage_target()
                .with_context(|| format!("Reviewing {}", safe_text(&host.name)))?
                .preview();
            members.push(Member {
                target: LinuxTriageTarget {
                    pane: NonZeroU64::new(host.pane).context("The SSH pane ID is missing")?,
                    connection_generation: NonZeroU64::new(plan.connection_generation)
                        .context("The SSH connection generation is missing")?,
                },
                endpoint: safe_text(&ssh_endpoint(&plan.user, &plan.host, plan.port)),
                host_key: safe_text(&plan.host_key_fingerprint),
            });
            plans.push(plan);
        }
        validate_linux_triage_endpoints(&plans)?;
        Ok(members)
    }

    fn group_triage_state(&mut self, id: TabId, revision: u64) -> Option<&mut State> {
        let state = &mut self.host_group_by_id_mut(id)?.triage;
        (state.revision == revision).then_some(state)
    }

    fn group_triage_review(&mut self, id: TabId, revision: u64) -> Option<&mut Review> {
        self.group_triage_state(id, revision)?.review.as_deref_mut()
    }

    pub(super) fn handle_host_group_triage(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let active = self.tabs.active_id() == Some(id);
        match action {
            Action::Open(expected) if active => {
                let members = self.reviewed_triage_hosts(id, Some(&expected));
                if let Some(group) = self.host_group_mut(id)
                    && group.triage.review.is_none()
                {
                    group.triage.begin(members);
                }
            }
            Action::Back(revision) if active => {
                if let Some(state) = self.group_triage_state(id, revision)
                    && state
                        .review
                        .as_ref()
                        .is_some_and(|review| review.phase.can_return())
                {
                    state.review = None;
                }
            }
            Action::EditName(revision, name) if active => {
                if let Some(review) = self.group_triage_review(id, revision)
                    && matches!(review.phase, Phase::Draft)
                    && review.name != name
                {
                    review.name = name;
                    review.feedback = None;
                }
            }
            Action::PickParent(revision) if active => self.pick_triage_parent(id, revision, ctx),
            Action::Picked(revision, result) => {
                if let Some(state) = self.group_triage_state(id, revision)
                    && let Some(review) = state.review.as_mut()
                    && matches!(review.phase, Phase::Picking)
                {
                    review.phase = Phase::Draft;
                    match result {
                        Ok(Some(path)) => state.parent = Some(path),
                        Ok(None) => (),
                        Err(error) => review.feedback = Some(error),
                    }
                }
            }
            Action::Run(revision) if active => self.run_group_triage(id, revision, ctx),
            Action::Cancel(revision) if active => {
                if let Some(review) = self.group_triage_review(id, revision)
                    && let Phase::Collecting(stop) = &mut review.phase
                    && let Some(stop) = stop.take()
                {
                    let _ = stop.send(());
                }
            }
            Action::Finished(revision, result) => {
                if let Some(review) = self.group_triage_review(id, revision)
                    && matches!(review.phase, Phase::Collecting(_))
                {
                    match result {
                        Ok(receipt) => review.phase = Phase::Saved(receipt),
                        Err(error) => {
                            review.phase = Phase::Draft;
                            review.feedback = Some(error);
                        }
                    }
                }
            }
            Action::OpenBatch(revision) if active => {
                if let Some(review) = self.group_triage_review(id, revision)
                    && let Phase::Saved(receipt) = &review.phase
                {
                    let artifact = Artifact {
                        kind: Kind::TriageBatch,
                        paths: vec![receipt.summary_path.clone()],
                    };
                    self.open_diagnostic_artifact(&artifact, ctx);
                }
            }
            _ => (),
        }
    }

    fn pick_triage_parent(&mut self, id: TabId, revision: u64, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(state) = self.group_triage_state(id, revision) else {
            return;
        };
        let Some(review) = state
            .review
            .as_mut()
            .filter(|review| matches!(review.phase, Phase::Draft))
        else {
            return;
        };
        let initial = state.parent.clone().unwrap_or_default();
        review.phase = Phase::Picking;
        review.feedback = None;
        let finished = move |result| message(id, Action::Picked(revision, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result =
                    file_picker::pick(owner, file_picker::Purpose::GroupTriageParent(initial))
                        .map(|file| file.map(|file| file.path))
                        .map_err(|error| format!("{error:#}"));
                finished(result)
            },
            finished(Err("The folder picker is unavailable".into())),
        );
    }

    fn run_group_triage(&mut self, id: TabId, revision: u64, ctx: &ComponentContext<Self>) {
        let current = self.reviewed_triage_hosts(id, None);
        let registry = self.registry.clone();
        let Some(state) = self.group_triage_state(id, revision) else {
            return;
        };
        let Some(review) = state
            .review
            .as_mut()
            .filter(|review| matches!(review.phase, Phase::Draft))
        else {
            return;
        };
        if !current.is_ok_and(|members| members == review.members) {
            review.phase = Phase::Stale;
            review.feedback = Some(STALE.into());
            return;
        }
        let Ok(Some(path)) = review.destination(state.parent.as_deref()) else {
            return;
        };
        let targets: Vec<_> = review.members.iter().map(|member| member.target).collect();
        if let Err(error) = validate_linux_triage_targets(&targets) {
            review.feedback = Some(format!("{error:#}"));
            return;
        }
        let (stop, stopped) = oneshot::channel();
        review.phase = Phase::Collecting(Some(stop));
        review.feedback = None;
        let finished = move |result| message(id, Action::Finished(revision, result));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> Result<_> {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build()?;
                    runtime.block_on(async move {
                        tokio::select! {
                            biased;
                            result = registry.collect_linux_triage(targets, path) => result,
                            _ = stopped => anyhow::bail!("Linux triage collection canceled"),
                        }
                    })
                })();
                finished(result.map_err(|error| format!("{error:#}")))
            },
            finished(Err("The triage worker is unavailable".into())),
        );
    }
}
