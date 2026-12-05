use super::{WatchComparison, inspect, *};
use crate::app::health::group_saved::watch::history::plot::{self, Metric};
use anyhow::{Context, Result};
use w11term::ssh::health::group::{
    comparison::{HostDeltas, Limits},
    watch::evidence::{Evidence, comparison::ArchiveSide},
};

pub struct Pair {
    title: String,
    baselines_match: bool,
    sides: [Side; 2],
    metric: Metric,
    round: usize,
}

struct Side {
    label: String,
    baseline: String,
    timing: String,
    policy: NamedPolicy,
    requested: u64,
    changes: Vec<Option<HostDeltas>>,
    rounds: Vec<Round>,
}

struct Round {
    caption: String,
    detail: Option<String>,
}

impl Pair {
    pub(super) fn load(comparison: &WatchComparison, index: usize) -> Result<Self> {
        let host = comparison
            .hosts()
            .get(index)
            .context("The comparison no longer has this host")?;
        let shared = comparison.shared_policy();
        let sides = comparison.inspect_watches(|side, evidence| {
            let label = side.pick(comparison.source_labels());
            Side::read(&evidence, host.endpoint(), label, shared)
                .with_context(|| format!("Reading {} host history", side.label()))
        })?;
        let metric = Metric::initial_pair(sides.each_ref().map(Side::series));
        Ok(Self {
            title: host.title(),
            baselines_match: comparison.baselines_match(),
            sides,
            metric,
            round: 0,
        })
    }

    pub(super) fn select_metric(&mut self, metric: Metric) {
        self.metric = metric;
    }

    pub(super) fn select_round(&mut self, round: usize) {
        if round < self.round_count() {
            self.round = round;
        }
    }

    fn round_count(&self) -> usize {
        self.sides[0].rounds.len().max(self.sides[1].rounds.len())
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let metric = visit.clone();
        let round = visit.clone();
        let [before, after] = &self.sides;
        let [before_chart, after_chart] = plot::compare(
            self.metric,
            self.sides.each_ref().map(Side::series),
            self.round,
        );
        StackPanel::new().spacing(8.0).children((
            TextBlock::new().text("Watch host history comparison").font_size(24.0),
            caption(&self.title),
            caption(if self.baselines_match {
                "Columns align by recorded round number. Both charts use the same scale and baseline."
            } else {
                "Columns align by recorded round number. The scale is shared and each watch uses its own baseline."
            }),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                ComboBox::new()
                    .automation_name("Compared watch history metric")
                    .items_source(Metric::ALL.map(Metric::label))
                    .selected_index(Some(self.metric.index()))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.and_then(|index| Metric::ALL.get(index)).map_or(
                            Message::ControlIdle,
                            |value| inspect::message(inspect::Action::HistoryMetric(metric.clone(), *value)),
                        )
                    })),
                ComboBox::new()
                    .automation_name("Compared watch history round")
                    .items_source((1..=self.round_count()).map(|round| format!("Round {round}")))
                    .selected_index(Some(self.round))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(
                            Message::ControlIdle,
                            |index| inspect::message(inspect::Action::HistoryRound(round.clone(), index)),
                        )
                    })),
            )),
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .rows([GridLength::Auto, GridLength::Auto, GridLength::Auto])
                .column_spacing(12.0)
                .row_spacing(6.0)
                .children((
                    before.heading(ArchiveSide::Before),
                    Border::new().grid_column(1).content(after.heading(ArchiveSide::After)),
                    Border::new().grid_row(1).content(before_chart),
                    Border::new().grid_row(1).grid_column(1).content(after_chart),
                    Border::new().grid_row(2).content(before.round_detail(ArchiveSide::Before, self.round)),
                    Border::new().grid_row(2).grid_column(1).content(after.round_detail(ArchiveSide::After, self.round)),
                )),
            caption("Gray marks zero and amber marks a policy limit. Blank columns have no measurement."),
        ))
    }
}

impl Side {
    fn read(
        evidence: &Evidence,
        endpoint: &str,
        label: &str,
        shared: Option<&NamedPolicy>,
    ) -> Result<Self> {
        let policy = shared.cloned().unwrap_or_else(|| evidence.rollout_policy());
        let review = shared
            .map(|policy| evidence.check_policy(policy.clone()))
            .transpose()?;
        let mut changes = Vec::with_capacity(evidence.rounds.len());
        let rounds = evidence
            .host_rounds(endpoint)?
            .into_iter()
            .enumerate()
            .map(|(index, round)| {
                let outcome = match (&review, round.host_index) {
                    (Some(review), Some(host)) => Some(
                        review
                            .host_outcome(index, host)
                            .context("The recheck has no verdict for this host")?,
                    ),
                    _ => round.host.map(|host| host.outcome),
                };
                changes.push(round.host.and_then(|host| host.deltas()));
                Ok(Round {
                    caption: round.caption_with_outcome(outcome),
                    detail: round.host.map(|host| host.detail()),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            label: safe_text(label),
            baseline: evidence.summary.baseline_caption(),
            timing: format!(
                "{} s between rounds · {} s round timeout",
                evidence.summary.interval_seconds, evidence.summary.timeout_seconds
            ),
            policy,
            requested: evidence.summary.samples_requested,
            changes,
            rounds,
        })
    }

    fn series(&self) -> (&[Option<HostDeltas>], Limits) {
        (&self.changes, self.policy.limits)
    }

    fn heading(&self, side: ArchiveSide) -> View {
        let label = side.label();
        StackPanel::new().spacing(4.0).children((
            caption(&format!("{label} · {}", self.label)),
            caption(&self.baseline),
            caption(&format!(
                "{label} policy · {}",
                safe_text(&self.policy.name)
            )),
            caption(&format!(
                "{} of {} rounds recorded",
                self.rounds.len(),
                self.requested
            )),
            caption(&self.timing),
        ))
    }

    fn round_detail(&self, side: ArchiveSide, round: usize) -> View {
        let label = side.label();
        self.rounds.get(round).map_or_else(
            || caption(&format!("{label} · Round {} was not recorded", round + 1)).into(),
            |sample| {
                StackPanel::new().spacing(4.0).children((
                    caption(&format!("{label} · {}", sample.caption)),
                    sample
                        .detail
                        .as_deref()
                        .map_or_else(View::empty, |detail| caption(detail).into()),
                ))
            },
        )
    }
}
