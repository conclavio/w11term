use super::*;
use w11term::ssh::health::{
    HISTORY_SLOTS,
    process_memory::history::comparison::budget::{
        Budget, Check, Metric, Reading, Report, Statistic,
    },
    saved::Outcome,
};

const TITLE: &str = "Memory budgets";
const SAVE: &str = "Save memory budget report…";
const MINIMUM: &str = "Minimum peak samples per recording";
const METRICS: [Metric; 3] = [Metric::Rss, Metric::Pss, Metric::PrivateSwap];
const STATISTICS: [Statistic; 2] = [Statistic::Peak, Statistic::Last];

pub enum Edit {
    Expanded(bool),
    Limit(usize, usize, String),
    Minimum(String),
}

#[derive(Default)]
pub(super) struct Draft {
    expanded: bool,
    limits: [[String; 2]; 3],
    minimum: String,
}

impl Draft {
    pub(super) fn update(&mut self, edit: Edit) {
        match edit {
            Edit::Expanded(expanded) => self.expanded = expanded,
            Edit::Limit(metric, statistic, value) => self.limits[metric][statistic] = value,
            Edit::Minimum(value) => self.minimum = value,
        }
    }

    pub(super) fn report<'a>(
        &self,
        comparison: &'a Comparison,
    ) -> Result<Option<Report<'a>>, String> {
        let minimum = self.minimum.trim();
        let minimum = if minimum.is_empty() {
            None
        } else {
            Some(
                minimum
                    .parse::<usize>()
                    .ok()
                    .filter(|count| (1..=HISTORY_SLOTS).contains(count))
                    .ok_or_else(|| {
                        format!("Minimum peak samples must be from 1 to {HISTORY_SLOTS}.")
                    })?,
            )
        };
        let mut limits = Vec::new();
        for (metric, fields) in METRICS.into_iter().zip(&self.limits) {
            for (statistic, field) in STATISTICS.into_iter().zip(fields) {
                let value = field.trim();
                if value.is_empty() {
                    continue;
                }
                let maximum_increase_bytes = value.parse().map_err(|_| {
                    format!(
                        "{} {} limit must be a nonnegative whole number of bytes.",
                        metric_name(metric),
                        statistic_name(statistic)
                    )
                })?;
                limits.push(Budget {
                    metric,
                    statistic,
                    maximum_increase_bytes,
                });
            }
        }
        if limits.is_empty() {
            return Ok(None);
        }
        comparison
            .check(&limits, minimum)
            .map(Some)
            .map_err(|error| format!("{error:#}"))
    }

    pub(super) fn view(
        &self,
        comparison: &Comparison,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let expand_visit = visit.clone();
        let body = if self.expanded {
            let min_visit = visit.clone();
            StackPanel::new().spacing(7.0).children((
                caption("Maximum increase (bytes)"),
                self.fields(visit, ctx),
                caption(MINIMUM),
                TextBox::new()
                    .automation_name(MINIMUM)
                    .placeholder_text("All scheduled")
                    .text(&self.minimum)
                    .on_text_changed(
                        ctx.callback(move |value| edit(&min_visit, Edit::Minimum(value))),
                    ),
                self.result(comparison, visit, export_idle, ctx),
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |open| edit(&expand_visit, Edit::Expanded(open))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(TITLE)),
                SlotView::new(ExpanderSlot::Content, body),
            ])
    }

    fn fields(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let mut fields = vec![
            KeyedView::new("peak", caption("Peak").grid_column(1)),
            KeyedView::new("ending", caption("Ending").grid_column(2)),
        ];
        for (row, metric) in METRICS.into_iter().enumerate() {
            let metric_label = metric_name(metric);
            fields.push(KeyedView::new(
                metric_label,
                caption(metric_label)
                    .grid_row(row as i32 + 1)
                    .vertical_alignment(VerticalAlignment::Center),
            ));
            for (column, statistic) in STATISTICS.into_iter().enumerate() {
                let visit = visit.clone();
                let label = format!(
                    "Max {metric_label} {} increase (bytes)",
                    statistic_name(statistic)
                );
                fields.push(KeyedView::new(
                    label.clone(),
                    TextBox::new()
                        .grid_row(row as i32 + 1)
                        .grid_column(column as i32 + 1)
                        .min_width(0.0)
                        .automation_name(&label)
                        .text(&self.limits[row][column])
                        .on_text_changed(
                            ctx.callback(move |value| {
                                edit(&visit, Edit::Limit(row, column, value))
                            }),
                        ),
                ));
            }
        }
        Grid::new()
            .rows([GridLength::Auto; 4])
            .columns([GridLength::Auto, GridLength::STAR, GridLength::STAR])
            .column_spacing(6.0)
            .row_spacing(5.0)
            .keyed_children(fields)
    }

    fn result(
        &self,
        comparison: &Comparison,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let report = match self.report(comparison) {
            Ok(None) => return caption("Enter one or more byte limits.").into(),
            Ok(Some(report)) => report,
            Err(error) => return caption(&error).into(),
        };
        let heading = match report.outcome {
            Outcome::Passed => "Memory budgets passed",
            Outcome::Exceeded => "Memory budget exceeded",
            Outcome::Inconclusive => "Memory budget check inconclusive",
        };
        let checks = report
            .checks()
            .iter()
            .enumerate()
            .map(|(index, check)| KeyedView::new(index, check_view(check)));
        let visit = visit.clone();
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(KeyedView::new("status", TextBlock::new().text(heading)))
                .chain(checks)
                .chain(std::iter::once(KeyedView::new(
                    "save",
                    Button::new()
                        .automation_name(SAVE)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .is_enabled(export_idle)
                        .on_click(ctx.callback(move |_| {
                            dispatch(super::super::Action::SaveHistoryBudget(visit.clone()))
                        }))
                        .content(SAVE),
                ))),
        )
    }
}

fn edit(visit: &Arc<()>, change: Edit) -> Message {
    dispatch(super::super::Action::CompareHistories(
        visit.clone(),
        super::Action::Budget(change),
    ))
}

fn check_view(check: &Check) -> View {
    let outcome = match check.outcome {
        Outcome::Passed => "Passed",
        Outcome::Exceeded => "Exceeded",
        Outcome::Inconclusive => "Inconclusive",
    };
    let label = format!(
        "{} {} · {outcome}",
        metric_name(check.metric),
        statistic_name(check.statistic)
    );
    let increase = check.observed_increase_bytes.map_or_else(
        || "Increase unavailable".into(),
        |increase| format!("Increase {increase} B"),
    );
    let coverage = |reading: &Reading| match check.statistic {
        Statistic::Peak => format!(
            "{} measured / {} required",
            reading.measured_buckets, reading.required_buckets
        ),
        Statistic::Last if reading.has_sample() => "final sample available".into(),
        Statistic::Last => "final sample unavailable".into(),
    };
    StackPanel::new().spacing(2.0).children((
        caption(&label),
        caption(&format!(
            "{increase} · Limit {} B",
            check.maximum_increase_bytes
        )),
        caption(&format!(
            "Before {} · After {}",
            coverage(&check.before),
            coverage(&check.after)
        )),
    ))
}

fn metric_name(metric: Metric) -> &'static str {
    match metric {
        Metric::Rss => "RSS",
        Metric::Pss => "PSS",
        Metric::PrivateSwap => "Private swap",
    }
}

fn statistic_name(statistic: Statistic) -> &'static str {
    match statistic {
        Statistic::Peak => "peak",
        Statistic::Last => "ending",
    }
}
