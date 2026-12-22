//! Move between observed rows of a single finding, independently of the
//! adjacent physical lines (which may describe other CPUs or devices).
use super::*;
use w11term::triage_comparison::Intervals;

struct Position {
    interval: usize,
    line: usize,
}

enum Origin {
    Finding(Focus),
    Process(compare::interval_chart::ProcessPlot),
}

pub(super) struct Cursor {
    origin: Origin,
    rows: Arc<[Position]>,
    labels: Option<Vec<String>>,
    selected: usize,
    peak: usize,
}

impl Cursor {
    pub(super) fn new(anchor: Focus, series: &Intervals<'_>, interval: usize) -> Option<Self> {
        let Intervals::Metric(metric) = series else {
            return None;
        };
        let observations = &metric.observations;
        let selected = observations.iter().position(|r| r.interval == interval)?;
        let peak = observations.iter().position(|r| r.peak)?;
        let labels = (observations.len() <= compare::MAX_INLINE_INTERVALS).then(|| {
            observations
                .iter()
                .map(|r| format!("Interval {} · {}", r.interval, metric.value_label(r.value)))
                .collect()
        });
        let rows = observations
            .iter()
            .map(|r| Position {
                interval: r.interval,
                line: r.stdout_line,
            })
            .collect();
        Some(Self {
            origin: Origin::Finding(anchor),
            rows,
            labels,
            selected,
            peak,
        })
    }

    pub(super) fn process(history: processes::History) -> Self {
        let origin = Origin::Process(compare::interval_chart::ProcessPlot::new(&history));
        let labels = (history.rows.len() <= compare::MAX_INLINE_INTERVALS).then(|| {
            history
                .rows
                .iter()
                .map(|r| format!("Interval {} · {:.1}% CPU", r.interval, r.cpu))
                .collect()
        });
        let rows = history
            .rows
            .into_iter()
            .map(|r| Position {
                interval: r.interval,
                line: r.line,
            })
            .collect();
        Self {
            origin,
            rows,
            labels,
            selected: history.peak,
            peak: history.peak,
        }
    }

    pub(super) fn finding(&self) -> Option<Focus> {
        match self.origin {
            Origin::Finding(anchor) => Some(anchor),
            Origin::Process(_) => None,
        }
    }

    pub(super) fn line(&self) -> usize {
        self.rows[self.selected].line
    }

    pub(super) fn interval(&self) -> usize {
        self.rows[self.selected].interval
    }

    fn view(&self, source: &Selection, ctx: &ViewContext<TerminalApp>) -> View {
        let controls = self.controls(source, ctx);
        let Origin::Process(plot) = &self.origin else {
            return controls;
        };
        let rows = self.rows.clone();
        let owner = Arc::downgrade(&source.starts);
        let from = source.focus;
        let pick = ctx.callback(move |interval: Option<usize>| {
            let Some(index) =
                interval.and_then(|n| rows.binary_search_by_key(&n, |r| r.interval).ok())
            else {
                return Message::ControlIdle;
            };
            message(Action::StepSource(Step {
                owner: owner.clone(),
                from,
                destination: Destination::Reading(index),
            }))
        });
        let chart = plot.view(self.interval(), &pick);
        StackPanel::new().spacing(4.0).children((chart, controls))
    }

    fn controls(&self, source: &Selection, ctx: &ViewContext<TerminalApp>) -> View {
        let count = self.rows.len();
        if count < 2 {
            return View::empty();
        }
        let selected = self.selected;
        let owner = Arc::downgrade(&source.starts);
        let from = source.focus;
        let jump = ctx.callback(move |index: usize| {
            if index == selected || index >= count {
                return Message::ControlIdle;
            }
            message(Action::StepSource(Step {
                owner: owner.clone(),
                from,
                destination: Destination::Reading(index),
            }))
        });
        let button = |label: &'static str, glyph: &'static str, index: usize| {
            let jump = jump.clone();
            title_tools::button(label)
                .is_enabled(index != selected && index < count)
                .on_click(move || {
                    let _ = jump.call(index);
                })
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        let pick = jump.clone();
        let selector: View = if let Some(labels) = &self.labels {
            ComboBox::new()
                .automation_name("Report interval")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .items_source(labels.iter().cloned())
                .selected_index(selected)
                .on_selection_changed(move |index: Option<usize>| {
                    if let Some(index) = index {
                        let _ = pick.call(index);
                    }
                })
                .into()
        } else {
            // Limit the number of native controls on long imported captures.
            // Only observed rows have a reading number. The heading retains
            // the actual interval number, including any intervening gaps.
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    TextBlock::new()
                        .text("Reading")
                        .vertical_alignment(VerticalAlignment::Center),
                    NumberBox::new()
                        .automation_name("Go to report reading")
                        .width(96.0)
                        .minimum(1.0)
                        .maximum(count as f64)
                        .value(Some((selected + 1) as f64))
                        .on_value_changed(move |value: Option<f64>| {
                            if let Some(n) = value {
                                let _ = pick.call((n.round() as usize).clamp(1, count) - 1);
                            }
                        })
                        .tooltip_with(title_tools::below("Enter a reading number and press Enter")),
                    TextBlock::new()
                        .text(format!("of {count}"))
                        .vertical_alignment(VerticalAlignment::Center),
                ))
        };
        Grid::new()
            .columns([
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .children((
                button("Previous reading", "\u{e76b}", selected.saturating_sub(1)),
                Border::new().grid_column(1).content(selector),
                Border::new().grid_column(2).content(button(
                    "Next reading",
                    "\u{e76c}",
                    selected + 1,
                )),
                Border::new()
                    .grid_column(3)
                    .content(button("Jump to peak", "\u{e9d2}", self.peak)),
            ))
    }
}

impl Selection {
    pub(super) fn reading_controls(&self, ctx: &ViewContext<TerminalApp>) -> View {
        match (&self.cursor, self.active_metric()) {
            (Some(cursor), Some(_)) => cursor.view(self, ctx),
            _ => View::empty(),
        }
    }

    pub(super) fn select_reading(&mut self, index: usize) -> bool {
        let Some(metric) = self.active_metric() else {
            return false;
        };
        let Some(cursor) = &mut self.cursor else {
            return false;
        };
        let Some(row) = cursor.rows.get(index) else {
            return false;
        };
        if !(1..=self.starts.len()).contains(&row.line) || index == cursor.selected {
            return false;
        }
        cursor.selected = index;
        self.focus = Focus::Stdout(row.line);
        self.mark_reading(Some(metric));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::triage_comparison::{MetricInterval, MetricIntervals};

    fn cursor(count: usize, selected: usize) -> Option<Box<Cursor>> {
        let series = Intervals::Metric(MetricIntervals {
            metric: TriageMetric::DeviceBusy,
            subject: Some("sda".into()),
            unit: "%",
            reported: count * 2,
            complete: true,
            mean: None,
            observations: (0..count)
                .map(|i| MetricInterval {
                    interval: 2 * i + 1,
                    value: if i == 0 { 0.0 } else { 80.0 },
                    stdout_line: 3 * i + 2,
                    text: "",
                    peak: i + 1 == count,
                })
                .collect(),
        });
        Cursor::new(
            Focus::Finding {
                index: 0,
                line: count * 3 - 1,
            },
            &series,
            selected,
        )
        .map(Box::new)
    }

    #[test]
    fn only_observed_intervals_are_selectable_and_long_reports_skip_the_label_list() {
        assert!(cursor(2, 2).is_none());
        let short = cursor(2, 1).unwrap();
        assert_eq!(
            short.labels.unwrap(),
            ["Interval 1 · 0.0%", "Interval 3 · 80.0%"]
        );
        let long = cursor(301, 601).unwrap();
        assert!(long.labels.is_none());
        assert_eq!((long.selected, long.peak, long.line()), (300, 300, 902));
    }

    #[test]
    fn reading_steps_preserve_the_guide_and_reject_stale_or_unrelated_rows() {
        let open = || {
            let mut source =
                Selection::new("header\nsda 0\nsdb 75\nheader\nsda 80", Focus::Stdout(2)).unwrap();
            source.cursor = cursor(2, 1);
            source.mark_reading(Some(TriageMetric::DeviceBusy));
            source
        };
        let mut source = open();
        let jump = |source: &Selection, index| Step {
            owner: Arc::downgrade(&source.starts),
            from: source.focus,
            destination: Destination::Reading(index),
        };
        let next = jump(&source, 1);
        assert!(!open().apply(&next));
        assert!(!source.apply(&jump(&source, 2)));
        assert!(source.apply(&next));
        assert_eq!(source.focus, Focus::Stdout(5));
        assert_eq!(source.cursor.as_ref().unwrap().interval(), 3);
        assert!(matches!(
            source.active_metric(),
            Some(TriageMetric::DeviceBusy)
        ));
        assert!(!source.apply(&next));
        let previous = jump(&source, 0);
        assert!(source.apply(&source.step(false)));
        assert!(!source.apply(&previous));
        assert!(!source.apply(&jump(&source, 0)));
        assert!(source.apply(&source.step(true)));
        assert!(source.apply(&previous));
        assert_eq!(source.focus, Focus::Stdout(2));
        assert!(matches!(
            source.active_metric(),
            Some(TriageMetric::DeviceBusy)
        ));
    }
}
