use super::{Action as PageAction, Page, Target, caption, comparison_rows};
use crate::app::{Message, TabId, TerminalApp, text_export};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, Local};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use w11term::ssh::health::{
    group::{
        SnapshotPlan,
        comparison::{Comparison, Limits},
        default_snapshot_timeout,
        report::Report,
        rollout_setup::NamedPolicy,
        watch::{
            DEFAULT_INTERVAL_SECONDS, DEFAULT_SAMPLES, Progress, Schedule,
            evidence::{self, RepeatPlan, WatchDocument},
        },
    },
    saved::Outcome,
};
use windows_reactor::*;

mod affected;

#[derive(Clone, Copy)]
pub enum Field {
    Samples,
    Interval,
}

#[derive(Clone)]
pub enum Action {
    Open,
    Back,
    Edit(Field, String),
    Start,
    Cancel,
    Reset,
    Select(usize),
    GroupExceeded(u64, usize),
    SaveRound,
    SaveWatch,
    CompareOriginal,
    Finished(Arc<()>, Result<Arc<Round>, String>),
}

pub(super) struct ViewState {
    baseline: Arc<Report>,
    original: Option<Arc<WatchDocument>>,
    shared_comparison_policy: Option<NamedPolicy>,
    pub(super) open: bool,
    samples: String,
    interval: String,
    error: Option<String>,
    run: Option<Run>,
}

#[derive(Clone)]
pub(in crate::app) struct ArchivedWatchRepeat {
    pub plan: RepeatPlan,
    pub original: Arc<WatchDocument>,
    pub keep_shared_policy: bool,
}

impl ArchivedWatchRepeat {
    pub(in crate::app) fn from_document(
        original: Arc<WatchDocument>,
        policy: Option<NamedPolicy>,
        keep_shared_policy: bool,
    ) -> Result<Self> {
        let evidence = original.evidence();
        let baseline = evidence
            .baseline_report()
            .cloned()
            .context("The selected watch has no embedded baseline")?;
        let plan = match policy {
            Some(policy) => evidence.repeat_plan_with_policy(baseline, policy)?,
            None => evidence.repeat_plan(baseline)?,
        };
        Ok(Self {
            plan,
            original,
            keep_shared_policy,
        })
    }
}

pub(in crate::app) struct WatchCapture {
    baseline: Arc<Report>,
    group: String,
    policy: String,
    limits: Limits,
    schedule: Schedule,
    timeout_seconds: u64,
    captured_at: DateTime<FixedOffset>,
    rounds: Vec<Arc<Round>>,
    status: evidence::Status,
    error: Option<String>,
}

impl WatchCapture {
    fn plan(&self) -> evidence::Plan<'_> {
        evidence::Plan {
            group: &self.group,
            policy: &self.policy,
            baseline: &self.baseline,
            limits: self.limits,
            schedule: self.schedule,
            timeout_seconds: self.timeout_seconds,
            captured_at: self.captured_at,
        }
    }

    fn checks(&self) -> Vec<(&Comparison, Outcome)> {
        self.rounds
            .iter()
            .map(|round| (round.comparison.as_ref(), round.outcome))
            .collect()
    }

    fn write(&self, file: impl io::Write) -> io::Result<()> {
        evidence::write(
            self.plan(),
            self.status,
            self.error.as_deref(),
            &self.checks(),
            file,
        )
        .map_err(|error| io::Error::other(format!("{error:#}")))
    }

    pub(in crate::app) fn document(&self) -> Result<Arc<WatchDocument>> {
        Ok(Arc::new(WatchDocument::capture(
            "Repeated watch".into(),
            self.plan(),
            self.status,
            self.error.as_deref(),
            &self.checks(),
        )?))
    }
}

struct Run {
    id: u64,
    group: String,
    roster: String,
    policy_name: String,
    limits: Limits,
    progress: Progress,
    timeout_seconds: u64,
    phase: Phase,
    rounds: Vec<Arc<Round>>,
    selected: Option<usize>,
}

enum Phase {
    Waiting(Instant),
    Sampling {
        ticket: Arc<()>,
        _cancel: oneshot::Sender<()>,
    },
    Finished,
    Canceled,
    Failed(String),
}

pub struct Round {
    comparison: Arc<Comparison>,
    outcome: Outcome,
    hosts: Arc<[(Outcome, String)]>,
    exceeded: affected::Logins,
}

struct Job {
    ticket: Arc<()>,
    canceled: oneshot::Receiver<()>,
    plan: SnapshotPlan,
    baseline: Arc<Report>,
    limits: Limits,
    timeout: Duration,
}

struct WatchNotice {
    watch: u64,
    message: String,
}

impl Job {
    fn collect(self) -> Result<Arc<Round>> {
        let sampled = affected::Logins::capture(&self.plan);
        let current = self.plan.collect_blocking(self.timeout, self.canceled)?;
        let comparison = Arc::new(Comparison::new(&self.baseline, &current)?);
        let report = comparison.check(&self.limits)?;
        Ok(Arc::new(Round {
            outcome: report.outcome,
            hosts: report.host_results().collect(),
            exceeded: sampled.over_limits(report.exceeded_endpoints()),
            comparison: Arc::clone(&comparison),
        }))
    }
}

impl Run {
    fn new(
        group: String,
        roster: String,
        policy: NamedPolicy,
        schedule: Schedule,
        timeout_seconds: u64,
    ) -> Self {
        static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_WATCH.fetch_add(1, Ordering::Relaxed),
            group,
            roster,
            policy_name: policy.name,
            limits: policy.limits,
            progress: Progress::new(schedule),
            timeout_seconds,
            phase: Phase::Waiting(Instant::now()),
            rounds: Vec::new(),
            selected: None,
        }
    }

    fn active(&self) -> bool {
        matches!(self.phase, Phase::Waiting(_) | Phase::Sampling { .. })
    }

    fn cancel(&mut self) {
        if self.active() {
            self.phase = Phase::Canceled;
        }
    }

    fn finish_round(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Arc<Round>, String>,
    ) -> Option<WatchNotice> {
        if !matches!(&self.phase, Phase::Sampling { ticket: pending, .. } if Arc::ptr_eq(pending, ticket))
        {
            return None;
        }
        let round = match result {
            Ok(round) => round,
            Err(error) => return Some(self.fail(error)),
        };
        let finished = self.progress.record(round.outcome);
        self.rounds.push(round);
        if finished {
            self.phase = Phase::Finished;
            self.completed_notice()
        } else {
            self.phase = Phase::Waiting(Instant::now() + self.progress.schedule.interval());
            None
        }
    }

    fn alert_round(&self) -> Option<usize> {
        if !matches!(self.phase, Phase::Finished) || self.progress.outcome == Outcome::Passed {
            return None;
        }
        self.rounds
            .iter()
            .position(|round| round.outcome == self.progress.outcome)
    }

    fn completed_notice(&self) -> Option<WatchNotice> {
        let index = self.alert_round()?;
        let round = &self.rounds[index];
        let headline = if round.outcome == Outcome::Exceeded {
            "Health watch exceeded limits"
        } else {
            "Health watch inconclusive"
        };
        let mut affected = round
            .comparison
            .hosts()
            .iter()
            .zip(round.hosts.iter())
            .filter(|(_, (outcome, _))| *outcome == round.outcome);
        let mut message = format!("{headline} · Round {}", index + 1);
        if let Some((host, _)) = affected.next() {
            let count = affected.count() + 1;
            if count > 1 {
                message.push_str(&format!(" · {count} hosts"));
            }
            message.push_str(&format!(" · {}", host.title()));
        }
        Some(WatchNotice {
            watch: self.id,
            message,
        })
    }

    fn fail(&mut self, error: String) -> WatchNotice {
        let message = format!(
            "Health watch inconclusive · {} of {} rounds · {error}",
            self.progress.completed,
            self.progress.schedule.samples(),
        );
        self.phase = Phase::Failed(error);
        WatchNotice {
            watch: self.id,
            message,
        }
    }

    fn retains_alert(&self, watch: u64) -> bool {
        self.id == watch && (matches!(self.phase, Phase::Failed(_)) || self.alert_round().is_some())
    }

    fn selected_round(&self) -> Option<(usize, &Arc<Round>)> {
        let index = self.selected.or_else(|| self.rounds.len().checked_sub(1))?;
        Some((index, self.rounds.get(index)?))
    }

    fn status(&self) -> String {
        let count = format!(
            "{} of {} rounds",
            self.progress.completed,
            self.progress.schedule.samples()
        );
        match self.phase {
            Phase::Waiting(_) | Phase::Sampling { .. } => format!("Watch running · {count}"),
            Phase::Finished => format!(
                "Watch finished · {count} · {}",
                self.progress.outcome.label()
            ),
            Phase::Canceled => format!("Watch canceled · {count}"),
            Phase::Failed(_) => format!("Watch stopped · {count} · Inconclusive"),
        }
    }
}

impl Page {
    pub(in crate::app) fn repeat_watch(
        ArchivedWatchRepeat {
            plan,
            original,
            keep_shared_policy,
        }: ArchivedWatchRepeat,
        group: String,
        roster: String,
    ) -> Self {
        let mut watch = ViewState::new(plan.baseline);
        watch.original = Some(original);
        watch.shared_comparison_policy = keep_shared_policy.then(|| plan.policy.clone());
        watch.open = true;
        watch.run = Some(Run::new(
            group,
            roster,
            plan.policy,
            plan.schedule,
            plan.timeout_seconds,
        ));
        Self {
            comparison: None,
            sources: None,
            policy: None,
            draft: None,
            policy_file: None,
            policy_error: None,
            watch: Some(watch),
        }
    }

    pub(in crate::app) fn retains_watch_alert(&self, watch: u64) -> bool {
        self.watch
            .as_ref()
            .and_then(|view| view.run.as_ref())
            .is_some_and(|run| run.retains_alert(watch))
    }

    pub(in crate::app) fn show_watch_alert(&mut self, watch: u64) {
        if let Some(view) = &mut self.watch
            && let Some(run) = &mut view.run
            && run.retains_alert(watch)
        {
            run.selected = run.alert_round();
            view.open = true;
        }
    }
}

impl ViewState {
    pub(super) fn new(baseline: Arc<Report>) -> Self {
        Self {
            baseline,
            original: None,
            shared_comparison_policy: None,
            open: false,
            samples: DEFAULT_SAMPLES.to_string(),
            interval: DEFAULT_INTERVAL_SECONDS.to_string(),
            error: None,
            run: None,
        }
    }

    pub(super) fn active(&self) -> bool {
        self.run.as_ref().is_some_and(Run::active)
    }

    fn capture(&self) -> Option<WatchCapture> {
        let run = self.run.as_ref()?;
        let (status, error) = match &run.phase {
            Phase::Waiting(_) | Phase::Sampling { .. } => (evidence::Status::InProgress, None),
            Phase::Finished => (evidence::Status::Finished, None),
            Phase::Canceled => (evidence::Status::Canceled, None),
            Phase::Failed(error) => (evidence::Status::Failed, Some(error.clone())),
        };
        Some(WatchCapture {
            baseline: Arc::clone(&self.baseline),
            group: run.group.clone(),
            policy: run.policy_name.clone(),
            limits: run.limits,
            schedule: run.progress.schedule,
            timeout_seconds: run.timeout_seconds,
            captured_at: Local::now().fixed_offset(),
            rounds: run.rounds.clone(),
            status,
            error,
        })
    }

    pub(super) fn due(&self, now: Instant) -> bool {
        matches!(
            self.run.as_ref().map(|run| &run.phase),
            Some(Phase::Waiting(next)) if now >= *next
        )
    }

    fn schedule(&self) -> Result<Schedule> {
        Schedule::new(
            self.samples
                .trim()
                .parse()
                .context("Enter a whole number of samples")?,
            self.interval
                .trim()
                .parse()
                .context("Enter a whole number of seconds")?,
        )
    }

    fn prepare_job(
        &mut self,
        plan: Result<SnapshotPlan, String>,
    ) -> Result<Option<Job>, WatchNotice> {
        let Some(run) = self.run.as_mut() else {
            return Ok(None);
        };
        if !matches!(run.phase, Phase::Waiting(_)) {
            return Ok(None);
        }
        let plan = plan.map_err(anyhow::Error::msg).and_then(|plan| {
            ensure!(
                plan.roster_token()? == run.roster,
                "The checked, shown SSH group roster changed"
            );
            Ok(plan)
        });
        let plan = plan.map_err(|error| run.fail(format!("{error:#}")))?;
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        run.phase = Phase::Sampling {
            ticket: Arc::clone(&ticket),
            _cancel: cancel,
        };
        Ok(Some(Job {
            ticket,
            canceled,
            plan,
            baseline: Arc::clone(&self.baseline),
            limits: run.limits,
            timeout: Duration::from_secs(run.timeout_seconds),
        }))
    }

    pub(super) fn view(
        &self,
        target: &Target,
        policy_name: Option<&str>,
        watch_only: bool,
        export_busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let applied_policy = self
            .run
            .as_ref()
            .map(|run| run.policy_name.as_str())
            .or(policy_name)?;
        let action = |action| target.click(PageAction::Watch(action), ctx);
        let back = Button::new()
            .on_click(action(Action::Back))
            .content(if watch_only {
                "Back to host group"
            } else {
                "Back to Health comparison"
            });
        let (controls, rows) = match &self.run {
            None => (View::empty(), self.setup(target, back, ctx)),
            Some(run) => {
                let selection = run.selected_round();
                let round_selection = if run.rounds.is_empty() {
                    View::empty()
                } else {
                    let target = target.clone();
                    ComboBox::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name("Health watch round")
                        .items_source(
                            run.rounds
                                .iter()
                                .enumerate()
                                .map(|(index, round)| {
                                    format!("Round {} · {}", index + 1, round.outcome.label())
                                })
                                .collect::<Vec<_>>(),
                        )
                        .selected_index(selection.map(|(index, _)| index))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                target.message(PageAction::Watch(Action::Select(index)))
                            })
                        }))
                        .into()
                };
                let controls = StackPanel::new().spacing(8.0).children((
                    caption(run.status()),
                    match &run.phase {
                        Phase::Failed(error) => caption(error.clone()).into(),
                        _ => View::empty(),
                    },
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            back,
                            if run.active() {
                                Button::new()
                                    .on_click(action(Action::Cancel))
                                    .content("Cancel watch")
                            } else if !watch_only {
                                Button::new()
                                    .is_enabled(policy_name.is_some())
                                    .on_click(action(Action::Reset))
                                    .content("New watch…")
                            } else {
                                View::empty()
                            },
                            Button::new()
                                .is_enabled(selection.is_some() && !export_busy)
                                .on_click(action(Action::SaveRound))
                                .content("Save round report…"),
                            Button::new()
                                .is_enabled(!export_busy)
                                .on_click(action(Action::SaveWatch))
                                .content("Save watch…"),
                        )),
                    self.original.as_ref().map_or_else(View::empty, |_| {
                        Button::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(!run.active() && !export_busy)
                            .on_click(action(Action::CompareOriginal))
                            .content("Compare with original…")
                    }),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            round_selection,
                            match selection {
                                Some((index, round))
                                    if matches!(target, Target::Live(..))
                                        && round.exceeded.count() > 0 =>
                                {
                                    Button::new()
                                        .automation_name("Group hosts over limits")
                                        .on_click(action(Action::GroupExceeded(run.id, index)))
                                        .content(format!(
                                            "Group hosts over limits ({})",
                                            round.exceeded.count()
                                        ))
                                }
                                _ => View::empty(),
                            },
                        )),
                    self.error
                        .as_ref()
                        .map_or_else(View::empty, |error| caption(error.clone()).into()),
                    selection.map_or_else(View::empty, |(_, round)| {
                        caption(round.comparison.current_caption()).into()
                    }),
                ));
                let rows = selection.map_or_else(View::empty, |(index, round)| {
                    comparison_rows(
                        Arc::clone(&round.comparison),
                        Some(Arc::clone(&round.hosts)),
                        index as u64,
                    )
                    .into()
                });
                (controls, rows)
            }
        };
        Some(
            Grid::new()
                .margin(16.0)
                .row_spacing(12.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    StackPanel::new().spacing(8.0).children((
                        TextBlock::new()
                            .text("SSH group Health watch")
                            .font_size(24.0),
                        caption(self.baseline.caption()),
                        caption(format!("Policy · {applied_policy}")),
                        controls,
                    )),
                    ScrollViewer::new()
                        .grid_row(1)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(rows),
                )),
        )
    }

    fn setup(&self, target: &Target, back: View, ctx: &ViewContext<TerminalApp>) -> View {
        let input = |field, label: &'static str, value: &str| {
            let target = target.clone();
            StackPanel::new().spacing(4.0).children((
                TextBlock::new().text(label),
                TextBox::new()
                    .automation_name(label)
                    .text(value)
                    .on_text_changed(ctx.callback(move |value| {
                        target.message(PageAction::Watch(Action::Edit(field, value)))
                    })),
            ))
        };
        StackPanel::new()
            .spacing(8.0)
            .max_width(460.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .children((
                input(Field::Samples, "Watch samples", &self.samples),
                input(Field::Interval, "Watch interval (seconds)", &self.interval),
                self.error
                    .as_ref()
                    .map_or_else(View::empty, |error| caption(error.clone()).into()),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        back,
                        Button::new()
                            .on_click(target.click(PageAction::Watch(Action::Start), ctx))
                            .content("Start watch"),
                    )),
            ))
    }
}

impl TerminalApp {
    pub(super) fn group_health_watch_action(
        &mut self,
        target: Target,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if matches!(action, Action::Start) {
            self.start_group_health_watch(target, ctx);
            return;
        }
        if let Action::GroupExceeded(watch, index) = action {
            self.group_exceeded_hosts(target, watch, index, ctx);
            return;
        }
        let background = matches!(action, Action::Finished(..));
        let Some(page) = self.group_comparison_mut(&target, !background) else {
            return;
        };
        if page.watch_only() && matches!(action, Action::Back) {
            if let Target::Live(id, revision) = target {
                self.close_live_group_health_comparison(id, revision);
                self.update_host_group_timer(ctx);
            }
            return;
        }
        let Some(watch) = &mut page.watch else { return };
        if matches!(action, Action::Open)
            && page.policy.is_some()
            && page.draft.is_none()
            && !watch.open
        {
            watch.open = true;
            return;
        }
        if !watch.open {
            return;
        }
        match action {
            Action::Edit(field, value) if watch.run.is_none() => {
                let input = match field {
                    Field::Samples => &mut watch.samples,
                    Field::Interval => &mut watch.interval,
                };
                *input = value;
                watch.error = None;
            }
            Action::Back | Action::Cancel => {
                if let Some(run) = &mut watch.run {
                    run.cancel();
                }
                if matches!(action, Action::Back) {
                    watch.open = false;
                    watch.error = None;
                }
            }
            Action::Reset if page.policy.is_some() && !watch.active() => {
                watch.run = None;
                watch.error = None;
            }
            Action::Select(index) => {
                if let Some(run) = &mut watch.run
                    && index < run.rounds.len()
                {
                    run.selected = (index + 1 != run.rounds.len()).then_some(index);
                    watch.error = None;
                }
            }
            Action::SaveRound => {
                let selected = watch
                    .run
                    .as_ref()
                    .and_then(|run| Some((run.limits, Arc::clone(run.selected_round()?.1))));
                if self.export.pending.is_none()
                    && let Some((limits, round)) = selected
                {
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthCheck,
                        move |file| {
                            round
                                .comparison
                                .check(&limits)
                                .map_err(io::Error::other)?
                                .write(file)
                        },
                        ctx,
                    );
                }
            }
            Action::SaveWatch => {
                if let Some(capture) = watch.capture() {
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthWatch,
                        move |file| capture.write(file),
                        ctx,
                    );
                }
            }
            Action::CompareOriginal => {
                let documents = (!watch.active())
                    .then(|| {
                        Some((
                            Arc::clone(watch.original.as_ref()?),
                            watch.capture()?,
                            watch.shared_comparison_policy.clone(),
                        ))
                    })
                    .flatten();
                if let Some((original, capture, shared_policy)) = documents
                    && self.export.pending.is_none()
                {
                    self.compare_repeated_group_health_watch(original, capture, shared_policy, ctx);
                }
            }
            Action::Finished(ticket, result) => {
                if let Some(notice) = watch
                    .run
                    .as_mut()
                    .and_then(|run| run.finish_round(&ticket, result))
                {
                    self.publish_health_watch_notice(&target, notice);
                }
            }
            _ => {}
        }
    }

    fn publish_health_watch_notice(&self, target: &Target, notice: WatchNotice) {
        if let Target::Live(id, _) = target
            && let Some(tab) = self.tabs.get(*id)
        {
            self.inbox.group_health_watch_needs_attention(
                *id,
                notice.watch,
                &tab.label,
                &notice.message,
            );
        }
    }

    fn start_group_health_watch(&mut self, target: Target, ctx: &ComponentContext<Self>) {
        let Target::Live(id, revision) = target else {
            return;
        };
        let Some(page) = self.group_comparison_mut(&target, true) else {
            return;
        };
        let (Some(policy), Some(watch)) = (&page.policy, &mut page.watch) else {
            return;
        };
        if !watch.open || watch.run.is_some() {
            return;
        }
        let schedule = match watch.schedule() {
            Ok(schedule) => schedule,
            Err(error) => {
                watch.error = Some(format!("{error:#}"));
                return;
            }
        };
        let policy = NamedPolicy {
            name: policy.name.clone(),
            limits: policy.limits,
        };
        let prepared = self
            .control_group_health_plan(id)
            .map_err(anyhow::Error::msg)
            .and_then(|plan| Ok((plan.roster_token()?, plan)));
        let Some(watch) = self
            .group_comparison_mut(&target, true)
            .and_then(|page| page.watch.as_mut())
        else {
            return;
        };
        let (roster, plan) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                watch.error = Some(format!("{error:#}"));
                return;
            }
        };
        watch.error = None;
        watch.run = Some(Run::new(
            plan.label.clone(),
            roster,
            policy,
            schedule,
            default_snapshot_timeout(),
        ));
        self.collect_group_health_watch_round(id, revision, Ok(plan), ctx);
        self.update_host_group_timer(ctx);
    }

    pub(in crate::app) fn collect_group_health_watch_round(
        &mut self,
        id: TabId,
        revision: u64,
        plan: Result<SnapshotPlan, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let target = Target::Live(id, revision);
        let Some(watch) = self
            .group_comparison_mut(&target, false)
            .and_then(|page| page.watch.as_mut())
        else {
            return;
        };
        let job = match watch.prepare_job(plan) {
            Ok(Some(job)) => job,
            Ok(None) => return,
            Err(notice) => {
                self.publish_health_watch_notice(&target, notice);
                return;
            }
        };
        let rejected = target.message(PageAction::Watch(Action::Finished(
            Arc::clone(&job.ticket),
            Err("The Health watch worker is unavailable".into()),
        )));
        ctx.spawn_background_with_rejection(
            move |_| {
                let ticket = Arc::clone(&job.ticket);
                target.message(PageAction::Watch(Action::Finished(
                    ticket,
                    job.collect().map_err(|error| format!("{error:#}")),
                )))
            },
            rejected,
        );
    }
}
