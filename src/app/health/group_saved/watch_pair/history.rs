use super::{WatchComparison, inspect, *};
use crate::app::health::group_saved::watch::history::plot::{self, Metric};
use anyhow::{Context, Result};
use w11term::ssh::health::group::{
    comparison::{HostDeltas, Limits},
    watch::evidence::{ComparedHostHistory, HostHistoryComparison, comparison::ArchiveSide},
};

pub struct Pair {
    report: Arc<HostHistoryComparison>,
    changes: [Vec<Option<HostDeltas>>; 2],
    metric: Metric,
    round: usize,
}

impl Pair {
    pub(super) fn load(comparison: &WatchComparison, index: usize) -> Result<Self> {
        let host = comparison
            .hosts()
            .get(index)
            .context("The comparison no longer has this host")?;
        let report = Arc::new(comparison.host_history_comparison(host.endpoint())?);
        let changes = report.sides().map(|side| {
            side.rounds
                .iter()
                .map(|round| round.host.as_ref()?.deltas())
                .collect()
        });
        let mut pair = Self {
            report,
            changes,
            metric: Metric::Cpu,
            round: 0,
        };
        pair.metric = Metric::initial_pair(pair.series());
        Ok(pair)
    }

    pub(super) fn report(&self) -> Arc<HostHistoryComparison> {
        Arc::clone(&self.report)
    }

    fn series(&self) -> [(&[Option<HostDeltas>], Limits); 2] {
        [
            (&self.changes[0], self.report.before.policy.limits),
            (&self.changes[1], self.report.after.policy.limits),
        ]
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
        self.changes[0].len().max(self.changes[1].len())
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let metric = visit.clone();
        let round = visit.clone();
        let export = visit.clone();
        let [before, after] = self.report.sides();
        let [before_chart, after_chart] = plot::compare(self.metric, self.series(), self.round);
        StackPanel::new().spacing(8.0).children((
            TextBlock::new().text("Watch host history comparison").font_size(24.0),
            caption(&self.report.title()),
            caption(if self.report.baseline_match {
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
                Button::new()
                    .is_enabled(export_idle)
                    .on_click(ctx.callback(move |_| {
                        Message::Health(super::super::super::Action::GroupSaved(
                            GroupAction::WatchHostHistoryExport(export.clone()),
                        ))
                    }))
                    .content("Save host comparison as JSON…"),
            )),
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .rows([GridLength::Auto, GridLength::Auto, GridLength::Auto])
                .column_spacing(12.0)
                .row_spacing(6.0)
                .children((
                    heading(before, ArchiveSide::Before),
                    Border::new().grid_column(1).content(heading(after, ArchiveSide::After)),
                    Border::new().grid_row(1).content(before_chart),
                    Border::new().grid_row(1).grid_column(1).content(after_chart),
                    Border::new().grid_row(2).content(round_detail(before, ArchiveSide::Before, self.round)),
                    Border::new().grid_row(2).grid_column(1).content(round_detail(after, ArchiveSide::After, self.round)),
                )),
            caption("Gray marks zero and amber marks a policy limit. Blank columns have no measurement."),
        ))
    }
}

fn heading(history: &ComparedHostHistory, side: ArchiveSide) -> View {
    let label = side.label();
    StackPanel::new().spacing(4.0).children((
        caption(&format!("{label} · {}", safe_text(&history.label))),
        caption(&history.watch.baseline_caption()),
        caption(&format!(
            "{label} policy · {}",
            safe_text(&history.policy.name)
        )),
        caption(&format!(
            "{} of {} rounds recorded",
            history.rounds.len(),
            history.watch.samples_requested
        )),
        caption(&format!(
            "{} s between rounds · {} s round timeout",
            history.watch.interval_seconds, history.watch.timeout_seconds
        )),
    ))
}

fn round_detail(history: &ComparedHostHistory, side: ArchiveSide, round: usize) -> View {
    let label = side.label();
    history.rounds.get(round).map_or_else(
        || caption(&format!("{label} · Round {} was not recorded", round + 1)).into(),
        |sample| {
            StackPanel::new().spacing(4.0).children((
                caption(&format!("{label} · {}", sample.caption())),
                sample
                    .host
                    .as_ref()
                    .map_or_else(View::empty, |host| caption(&host.detail()).into()),
            ))
        },
    )
}
