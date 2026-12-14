use super::{WatchComparison, inspect, *};
use crate::app::health::group_saved::watch::{
    RoundFocus,
    history::plot::{self, Metric, TimeAxis},
};
use crate::app::health::{
    journal_services::Discovery,
    saved_logs::{JournalDraft, JournalEdit, JournalSourceKind},
};
use anyhow::{Context, Result};
use w11term::ssh::health::group::{
    comparison::{HostDeltas, Limits},
    watch::evidence::{ComparedHostHistory, HostHistoryComparison, comparison::ArchiveSide},
};

mod elapsed;
pub(super) mod journal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    Round,
    Elapsed,
}

impl Alignment {
    const ALL: [Self; 2] = [Self::Round, Self::Elapsed];

    fn label(self) -> &'static str {
        match self {
            Self::Round => "Round number",
            Self::Elapsed => "Elapsed time",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Round => 0,
            Self::Elapsed => 1,
        }
    }
}

pub struct Pair {
    index: usize,
    report: Arc<HostHistoryComparison>,
    changes: [Vec<Option<HostDeltas>>; 2],
    timeline: elapsed::Timeline,
    metric: Metric,
    alignment: Alignment,
    selected: usize,
    journal: JournalDraft,
    journal_window: JournalWindow,
    journal_pane: Option<Connection>,
    pub(super) journal_services: Discovery<journal::Request>,
}

impl Pair {
    pub(super) fn load(comparison: &WatchComparison, index: usize) -> Result<Self> {
        let host = comparison
            .hosts()
            .get(index)
            .context("The comparison no longer has this host")?;
        let report = Arc::new(comparison.host_history_comparison(host.endpoint())?);
        let timeline = elapsed::Timeline::new(report.sides())?;
        let changes = report.sides().map(|side| {
            side.rounds
                .iter()
                .map(|round| round.host.as_ref()?.deltas())
                .collect()
        });
        let mut pair = Self {
            index,
            report,
            changes,
            timeline,
            metric: Metric::Cpu,
            alignment: Alignment::Round,
            selected: 0,
            journal: JournalDraft::default(),
            journal_window: JournalWindow::default(),
            journal_pane: None,
            journal_services: Discovery::default(),
        };
        pair.metric = Metric::initial_pair(pair.series());
        Ok(pair)
    }

    pub(super) fn point(&self) -> WatchPoint {
        WatchPoint {
            host: self.index,
            elapsed: self.alignment == Alignment::Elapsed,
            slot: self.selected,
            metric: self.metric.index(),
        }
    }

    pub(super) fn focus(&mut self, point: WatchPoint) -> Result<()> {
        let alignment = if point.elapsed {
            Alignment::Elapsed
        } else {
            Alignment::Round
        };
        self.select_alignment(alignment);
        self.select_metric(
            *Metric::ALL
                .get(point.metric)
                .context("Chart metric unavailable")?,
        );
        self.select_round(alignment, point.slot);
        anyhow::ensure!(self.point() == point, "The reviewed reading is unavailable");
        Ok(())
    }

    pub(super) fn reading(&self, withheld: [bool; 2]) -> String {
        let at = match self.alignment {
            Alignment::Round => format!("Round {}", self.selected + 1),
            Alignment::Elapsed => format!("Elapsed {}", self.timeline.slots[self.selected].label()),
        };
        let mut text = format!("{} · {at}", self.metric.label());
        let selections = self.selected_rounds();
        for (i, label) in ["Before", "After"].into_iter().enumerate() {
            text.push_str(&format!("\n{label}"));
            if withheld[i] {
                text.push_str(" · [withheld after edits]");
                continue;
            }
            let Some(index) = selections[i] else {
                text.push_str(" · No round at this position");
                continue;
            };
            let round = &self.report.sides()[i].rounds[index];
            text.push_str(&format!(" round {}", index + 1));
            if let Some(host) = &round.host {
                let value = host
                    .deltas()
                    .and_then(|d| self.metric.review_value(d))
                    .unwrap_or_else(|| "Reading unavailable".to_owned());
                text.push_str(&format!(
                    " · {value} · Host verdict {}",
                    host.outcome.label()
                ));
            } else {
                text.push_str(" · Host absent");
            }
        }
        text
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

    pub(super) fn edit_journal(&mut self, edit: JournalEdit) {
        self.journal.edit(edit);
        if self.journal.source != JournalSourceKind::Service {
            self.journal_services.cancel_pending();
        }
    }

    pub(super) fn select_journal_window(&mut self, window: JournalWindow) {
        if self.journal_window != window {
            self.journal_window = window;
            self.journal_services = Discovery::default();
        }
    }

    pub(super) fn select_alignment(&mut self, alignment: Alignment) {
        if self.alignment == alignment {
            return;
        }
        self.journal_services.cancel_pending();
        let anchor = self
            .selected_rounds()
            .into_iter()
            .enumerate()
            .find_map(|(side, round)| round.map(|round| (side, round)));
        self.selected = anchor
            .and_then(|(side, round)| match alignment {
                Alignment::Round => Some(round),
                Alignment::Elapsed => self.timeline.slot_for(side, round),
            })
            .unwrap_or_default();
        self.alignment = alignment;
    }

    pub(super) fn select_round(&mut self, alignment: Alignment, index: usize) {
        if self.alignment == alignment && index != self.selected && index < self.selection_count() {
            self.journal_services.cancel_pending();
            self.selected = index;
        }
    }

    pub(super) fn round_focus(&self, side: ArchiveSide, round_index: usize) -> Option<RoundFocus> {
        if side.pick(self.selected_rounds()) != Some(round_index) {
            return None;
        }
        let round = side.pick(self.report.sides()).rounds.get(round_index)?;
        Some(RoundFocus {
            round_index,
            host_index: round.host_index,
        })
    }

    fn selection_count(&self) -> usize {
        match self.alignment {
            Alignment::Round => self.round_count(),
            Alignment::Elapsed => self.timeline.slots.len(),
        }
    }

    fn selected_rounds(&self) -> [Option<usize>; 2] {
        match self.alignment {
            Alignment::Round => self
                .changes
                .each_ref()
                .map(|points| (self.selected < points.len()).then_some(self.selected)),
            Alignment::Elapsed => self
                .timeline
                .slots
                .get(self.selected)
                .map_or([None; 2], |slot| slot.rounds),
        }
    }

    fn round_count(&self) -> usize {
        self.changes[0].len().max(self.changes[1].len())
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let metric = visit.clone();
        let alignment_visit = visit.clone();
        let round = visit.clone();
        let export = visit.clone();
        let [before, after] = self.report.sides();
        let alignment = self.alignment;
        let rounds = self.selected_rounds();
        let elapsed = (alignment == Alignment::Elapsed)
            .then(|| self.timeline.slots.get(self.selected))
            .flatten()
            .map(|slot| {
                [0, 1].map(|side| TimeAxis {
                    columns: &self.timeline.columns,
                    positions: &self.timeline.positions[side],
                    selected: rounds[side],
                    cursor: slot.column,
                })
            });
        let [before_chart, after_chart] =
            plot::compare(self.metric, self.series(), self.selected, elapsed);
        let (selector_name, items, alignment_note, missing) = match alignment {
            Alignment::Round => (
                "Compared watch history round",
                (1..=self.round_count())
                    .map(|round| format!("Round {round}"))
                    .collect::<Vec<_>>(),
                "Columns align by recorded round number.",
                format!("Round {} was not recorded", self.selected + 1),
            ),
            Alignment::Elapsed => (
                "Compared watch history time",
                self.timeline
                    .slots
                    .iter()
                    .map(elapsed::Slot::label)
                    .collect(),
                "Positions show elapsed time since each watch's first recorded round.",
                "No round at this elapsed time".into(),
            ),
        };
        let baseline_note = if self.report.baseline_match {
            "Both charts use the same scale and baseline."
        } else {
            "The scale is shared and each watch uses its own baseline."
        };
        StackPanel::new().spacing(8.0).children((
            TextBlock::new().text("Watch host history comparison").font_size(24.0),
            caption(&self.report.title()),
            caption(&format!("{alignment_note} {baseline_note}")),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                ComboBox::new()
                    .automation_name("Watch history alignment")
                    .items_source(Alignment::ALL.map(Alignment::label))
                    .selected_index(Some(alignment.index()))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.and_then(|index| Alignment::ALL.get(index)).map_or(
                            Message::ControlIdle,
                            |value| inspect::message(inspect::Action::HistoryAlignment(alignment_visit.clone(), *value)),
                        )
                    })),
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
                    .automation_name(selector_name)
                    .items_source(items)
                    .selected_index((self.selection_count() > 0).then_some(self.selected))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(
                            Message::ControlIdle,
                            |index| inspect::message(inspect::Action::HistoryRound(round.clone(), alignment, index)),
                        )
                    })),
            )),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                Button::new()
                    .is_enabled(export_idle)
                    .on_click(ctx.callback(move |_| {
                        Message::Health(super::super::super::Action::GroupSaved(
                            GroupAction::WatchHostHistoryExport(export.clone()),
                        ))
                    }))
                    .content("Save host comparison as JSON…"),
                if alignment == Alignment::Elapsed {
                    self.timeline.range().map_or_else(View::empty, |range| {
                        caption(&format!("Elapsed time · {range}")).vertical_alignment(VerticalAlignment::Center).into()
                    })
                } else {
                    View::empty()
                },
            )),
            journal::actions(self, visit, app, export_idle, ctx),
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
                    Border::new().grid_row(2).content(
                        self.round_detail(ArchiveSide::Before, &missing, visit, export_idle, ctx),
                    ),
                    Border::new().grid_row(2).grid_column(1).content(
                        self.round_detail(ArchiveSide::After, &missing, visit, export_idle, ctx),
                    ),
                )),
            caption(match alignment {
                Alignment::Round => "Gray marks zero and amber marks a policy limit. Blank columns have no measurement.",
                Alignment::Elapsed => "Gray marks zero and amber marks a policy limit. The vertical line marks the selected time.",
            }),
        ))
    }

    fn round_detail(
        &self,
        side: ArchiveSide,
        missing: &str,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let label = side.label();
        let Some(round) = side.pick(self.selected_rounds()) else {
            return caption(&format!("{label} · {missing}")).into();
        };
        let sample = &side.pick(self.report.sides()).rounds[round];
        let visit = visit.clone();
        StackPanel::new().spacing(4.0).children((
            caption(&format!("{label} · {}", sample.caption())),
            sample
                .host
                .as_ref()
                .map_or_else(View::empty, |host| caption(&host.detail()).into()),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(export_idle)
                .on_click(ctx.callback(move |_| {
                    inspect::message(inspect::Action::InspectHistoryRound(
                        visit.clone(),
                        side,
                        round,
                    ))
                }))
                .content(format!("Inspect {label} round {}", sample.number())),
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
