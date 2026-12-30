use super::*;
use w11term::{
    ssh::TriageDelta,
    triage_comparison::{IntervalPair, MetricIntervals},
};

const HEIGHT: f64 = 48.0;
const MAX_COLUMNS: usize = 40;

type Pick = windows_reactor::Callback<Option<usize>>;

pub(super) fn navigator(count: usize, selected: Option<usize>, idle: bool, pick: Pick) -> View {
    let step = |name: &'static str, glyph: &'static str, target: Option<usize>| {
        let pick = pick.clone();
        title_tools::button(name)
            .is_enabled(idle && target.is_some())
            .on_click(move || {
                let _ = pick.call(target);
            })
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    };
    let previous = selected.map(|n| n - 1).filter(|&n| n != 0);
    let next = Some(selected.unwrap_or(0) + 1).filter(|&n| n <= count);
    let enter = pick.clone();
    let clear = pick.clone();
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children((
            step("Previous interval", "\u{e76b}", previous),
            TextBlock::new()
                .text("Interval")
                .vertical_alignment(VerticalAlignment::Center),
            NumberBox::new()
                .automation_name("Go to interval")
                .width(102.0)
                .minimum(1.0)
                .maximum(count as f64)
                .value(selected.map(|n| n as f64))
                .is_enabled(idle)
                .on_value_changed(move |number: Option<f64>| {
                    let target = number.map(|n| (n.round() as usize).clamp(1, count));
                    if selected != target {
                        let _ = enter.call(target);
                    }
                })
                .tooltip_with(title_tools::below(
                    "Enter an interval number and press Enter",
                )),
            TextBlock::new()
                .text(format!("of {count}"))
                .vertical_alignment(VerticalAlignment::Center),
            step("Next interval", "\u{e76c}", next),
            title_tools::button("Clear interval selection")
                .is_enabled(idle && selected.is_some())
                .on_click(move || {
                    let _ = clear.call(None);
                })
                .content(FontIcon::new().glyph("\u{e711}"))
                .tooltip_with(title_tools::below("Return to the chart overview")),
        ))
}

fn scale_with_changes(scale: String, pair: &IntervalPair<'_>, pick: Option<&Pick>) -> KeyedView {
    let changes = pair.largest_changes();
    if changes.increase.is_none() && changes.decrease.is_none() {
        return detail("scale", scale);
    }
    let jump = |column, label: &str, target: Option<(usize, TriageDelta)>| -> View {
        let Some((n, delta)) = target else {
            return View::empty();
        };
        let pick = pick.cloned();
        Button::new()
            .grid_column(column)
            .style(ButtonStyle::Subtle)
            .automation_name(format!("{label} · Interval {n} · {delta}"))
            .is_enabled(pick.is_some())
            .on_click(move || {
                if let Some(pick) = &pick {
                    let _ = pick.call(Some(n));
                }
            })
            .content(
                TextBlock::new()
                    .text(format!("{label}  {delta}"))
                    .text_wrapping(TextWrapping::Wrap),
            )
            .tooltip_with(title_tools::below(format!(
                "Go to {}",
                pair.change_label(n)
            )))
    };
    let width = |shown| {
        if shown {
            GridLength::Star(1.0)
        } else {
            GridLength::Auto
        }
    };
    KeyedView::new(
        "scale",
        Grid::new()
            .columns([
                GridLength::Star(2.0),
                width(changes.increase.is_some()),
                width(changes.decrease.is_some()),
            ])
            .column_spacing(4.0)
            .children((
                TextBlock::new()
                    .text(scale)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                jump(1, "Largest increase", changes.increase),
                jump(2, "Largest decrease", changes.decrease),
            )),
    )
}

pub(super) fn view(pair: &IntervalPair<'_>, selected: Option<usize>, pick: Option<&Pick>) -> View {
    let [before, after] = &pair.sides;
    let plot = Plot::new(before, after);
    if plot.intervals == 0 {
        return View::empty();
    }
    let scale = match before {
        Intervals::Process(_) => format!("Shared CPU scale 0–{:.0}%", plot.scale),
        Intervals::Metric(series) => {
            let note = match series.metric {
                TriageMetric::CpuBusy
                | TriageMetric::RunnableTasks
                | TriageMetric::BlockedTasks
                | TriageMetric::SystemIoWait
                | TriageMetric::SystemSteal
                | TriageMetric::SwapIn
                | TriageMetric::SwapOut => "Excludes the since-boot row",
                TriageMetric::DeviceBusy
                | TriageMetric::DiskQueue
                | TriageMetric::IoLatency
                | TriageMetric::DiskRead
                | TriageMetric::DiskWrite
                | TriageMetric::DiskThroughput
                | TriageMetric::DiskReadIops
                | TriageMetric::DiskWriteIops
                | TriageMetric::DiskIops => "An empty interval has no recorded device reading",
                _ => "Aligned by reported interval number",
            };
            format!("Shared scale 0–{} · {note}", series.value_label(plot.scale))
        }
    };
    let mut sections = vec![
        scale_with_changes(scale, pair, pick),
        KeyedView::new(
            "charts",
            columns(
                plot.chart(
                    SIDES[0],
                    before,
                    [Color::rgb(96, 165, 230), Color::rgb(197, 226, 255)],
                    selected,
                    Interaction::Compare(pick),
                ),
                plot.chart(
                    SIDES[1],
                    after,
                    [Color::rgb(120, 193, 152), Color::rgb(188, 238, 207)],
                    selected,
                    Interaction::Compare(pick),
                ),
            ),
        ),
    ];
    if plot.stride > 1 {
        sections.push(detail(
            "sample-grouping",
            format!(
                "Bars show the peak across up to {} reported intervals",
                plot.stride
            ),
        ));
    }
    StackPanel::new().spacing(4.0).keyed_children(sections)
}

enum Interaction<'a> {
    Compare(Option<&'a Pick>),
    Inspect(&'a Pick),
    Track(&'a Pick, Option<usize>),
}

fn measurement_scale(plot: &Plot, probe: &str, metric: &MetricIntervals<'_>) -> String {
    let mut scale = format!("Scale 0–{}", metric.value_label(plot.scale));
    if probe == "vmstat" {
        scale.push_str(" · Excludes the since-boot row");
    }
    if plot.stride > 1 {
        let _ = write!(
            scale,
            " · Peak per group of up to {} intervals",
            plot.stride
        );
    }
    scale
}

pub(in crate::app::triage) fn finding(
    series: &Intervals<'_>,
    probe: &str,
    inspect: &Pick,
) -> Option<KeyedView> {
    let Intervals::Metric(metric) = series else {
        return None;
    };
    let peak = metric.observations.iter().find(|r| r.peak)?.interval;
    let plot = Plot::from_series(series, None);
    let scale = measurement_scale(&plot, probe, metric);
    let chart = plot.chart(
        probe,
        series,
        [Color::rgb(96, 165, 230), Color::rgb(197, 226, 255)],
        Some(peak),
        Interaction::Inspect(inspect),
    );
    Some(KeyedView::new(
        "finding-chart",
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(interval_title(metric.metric))
                .font_weight(FontWeight::SEMI_BOLD),
            chart,
            TextBlock::new()
                .text(scale)
                .font_size(12.0)
                .text_wrapping(TextWrapping::Wrap),
        )),
    ))
}

struct Plot {
    intervals: usize,
    stride: usize,
    scale: f64,
}

struct Bars<'a> {
    side: &'a str,
    caption: &'a str,
    values: &'a [Column],
    metric: bool,
}

// Keep at most MAX_COLUMNS formatted readings per visit. Moving the
// selection doesn't rescan the report or retain any raw output.
pub(in crate::app::triage) struct ReadingPlot {
    plot: Plot,
    values: Vec<Column>,
    side: String,
    caption: String,
    metric: bool,
}

impl ReadingPlot {
    pub(in crate::app::triage) fn measurement(probe: &str, series: &Intervals<'_>) -> Option<Self> {
        let Intervals::Metric(metric) = series else {
            return None;
        };
        let plot = Plot::from_series(series, None);
        let values = plot.values(series);
        let caption = format!(
            "{} · {}",
            series.coverage_label(interval_title(metric.metric)),
            measurement_scale(&plot, probe, metric),
        );
        Some(Self {
            plot,
            values,
            side: probe.into(),
            caption,
            metric: true,
        })
    }

    pub(in crate::app::triage) fn process(history: &processes::History) -> Self {
        let peak = &history.rows[history.peak];
        let plot = Plot::scaled(history.reported, peak.cpu.max(100.0).ceil());
        let values = plot.columns(
            history.reported,
            history.rows.iter().map(|r| (r.interval, r.cpu)),
            false,
        );
        let side = format!("PID {}", history.pid);
        let mut caption = format!(
            "{side} · UID {} · {} · {} of {} intervals · Peak {:.1}% at interval {}",
            history.uid,
            display_output(&history.command),
            history.rows.len(),
            history.reported,
            peak.cpu,
            peak.interval,
        );
        if !history.complete {
            caption.push_str(" · Incomplete probe");
        }
        Self {
            plot,
            values,
            side,
            caption,
            metric: false,
        }
    }

    pub(in crate::app::triage) fn view(
        &self,
        selected: usize,
        pinned: Option<usize>,
        pick: &Pick,
    ) -> View {
        if self.plot.intervals == 1 {
            return TextBlock::new()
                .text(&self.caption)
                .text_wrapping(TextWrapping::Wrap)
                .into();
        }
        self.plot.render(
            Bars {
                side: &self.side,
                caption: &self.caption,
                values: &self.values,
                metric: self.metric,
            },
            [Color::rgb(96, 165, 230), Color::rgb(197, 226, 255)],
            Some(selected),
            Interaction::Track(pick, pinned),
        )
    }
}

#[derive(Default)]
struct Column {
    reported: usize,
    observed: usize,
    peak: Option<f64>,
    // Formatted with the original metric (units, precision and task count).
    measurement: Option<String>,
    // Open a real sample on this side. A column without an observation
    // still has a position on the shared axis, including past this capture.
    target: usize,
}

impl Plot {
    fn new(before: &Intervals<'_>, after: &Intervals<'_>) -> Self {
        Self::from_series(before, Some(after))
    }

    fn from_series(before: &Intervals<'_>, after: Option<&Intervals<'_>>) -> Self {
        let intervals = before.reported().max(after.map_or(0, Intervals::reported));
        let minimum = match before {
            Intervals::Metric(series) if series.unit != "%" => 1.0,
            _ => 100.0,
        };
        let scale = before
            .points()
            .chain(after.into_iter().flat_map(Intervals::points))
            .map(|(_, value)| value)
            .fold(minimum, f64::max)
            .ceil();
        Self::scaled(intervals, scale)
    }

    fn scaled(intervals: usize, scale: f64) -> Self {
        Self {
            intervals,
            stride: intervals.div_ceil(MAX_COLUMNS).max(1),
            scale,
        }
    }

    fn values(&self, series: &Intervals<'_>) -> Vec<Column> {
        let mut columns = self.columns(
            series.reported(),
            series.points(),
            matches!(series, Intervals::Metric(_)),
        );
        if let Intervals::Metric(metric) = series {
            for column in &mut columns {
                column.measurement = column.peak.map(|value| metric.value_label(value));
            }
        }
        columns
    }

    fn columns(
        &self,
        reported: usize,
        points: impl Iterator<Item = (usize, f64)>,
        last_on_tie: bool,
    ) -> Vec<Column> {
        let mut columns: Vec<_> = (0..self.intervals.div_ceil(self.stride))
            .map(|column| Column {
                target: column * self.stride + 1,
                reported: reported
                    .saturating_sub(column * self.stride)
                    .min(self.stride),
                ..Column::default()
            })
            .collect();
        for (interval, value) in points {
            let column = &mut columns[self.column_index(interval)];
            column.observed += 1;
            // Process summaries retain the first peak. The system and
            // named resource measurements use the last occurrence.
            if column
                .peak
                .is_none_or(|peak| value > peak || (value == peak && last_on_tie))
            {
                column.peak = Some(value);
                column.target = interval;
            }
        }
        columns
    }

    fn column_index(&self, interval: usize) -> usize {
        (interval - 1) / self.stride
    }

    fn bar_height(&self, value: f64) -> f64 {
        value / self.scale * HEIGHT
    }

    fn chart(
        &self,
        side: &str,
        series: &Intervals<'_>,
        [bar_color, selected_bar]: [Color; 2],
        selected_interval: Option<usize>,
        interaction: Interaction<'_>,
    ) -> View {
        let caption = match interaction {
            Interaction::Compare(_) => side.to_owned(),
            _ => series.coverage_label(side),
        };
        let metric = matches!(series, Intervals::Metric(_));
        self.render(
            Bars {
                side,
                caption: &caption,
                values: &self.values(series),
                metric,
            },
            [bar_color, selected_bar],
            selected_interval,
            interaction,
        )
    }

    fn render(
        &self,
        Bars {
            side,
            caption,
            values,
            metric,
        }: Bars<'_>,
        [bar_color, selected_bar]: [Color; 2],
        selected_interval: Option<usize>,
        interaction: Interaction<'_>,
    ) -> View {
        let selected_column = selected_interval.map(|interval| self.column_index(interval));
        let pinned = match interaction {
            Interaction::Track(_, interval) => interval,
            _ => None,
        };
        let name = if metric { "measurement" } else { "process CPU" };
        let cells = values.iter().enumerate().map(|(index, column)| {
            let first = index * self.stride + 1;
            let last = ((index + 1) * self.stride).min(self.intervals);
            let interval = if first == last {
                format!("{side} interval {first}")
            } else {
                format!("{side} intervals {first}–{last}")
            };
            let (status, background, selected_background) = match (column.reported, column.peak) {
                (0, _) => (
                    OUTSIDE_INTERVALS.into(),
                    Color::rgb(26, 26, 28),
                    Color::rgb(53, 56, 66),
                ),
                (_, None) => (
                    if metric {
                        "No valid reading"
                    } else {
                        NOT_OBSERVED
                    }
                    .into(),
                    Color::rgb(35, 35, 38),
                    Color::rgb(64, 67, 78),
                ),
                (reported, Some(value)) => {
                    let reading = column
                        .measurement
                        .clone()
                        .unwrap_or_else(|| format!("{value:.1}% CPU"));
                    let status = if first == last {
                        reading
                    } else {
                        format!(
                            "Peak {reading} · {} of {reported} reported intervals observed",
                            column.observed
                        )
                    };
                    (status, Color::rgb(48, 48, 52), Color::rgb(78, 81, 94))
                }
            };
            let selected = selected_column == Some(index);
            let selection = match (&interaction, selected) {
                (_, false) => "",
                (Interaction::Compare(_) | Interaction::Track(..), true) => " · Selected",
                (Interaction::Inspect(_), true) if first != last => " · Report peak",
                (Interaction::Inspect(_), true) => " · Peak",
            };
            let pick = match interaction {
                Interaction::Compare(pick) => pick,
                Interaction::Inspect(pick) | Interaction::Track(pick, _) => {
                    column.peak.map(|_| pick)
                }
            };
            let mut label = format!("{interval} · {status}{selection}");
            if first != last
                && matches!(interaction, Interaction::Track(..))
                && selected
                && let Some(n) = selected_interval
            {
                let _ = write!(label, " interval {n}");
            }
            let pin = pinned.filter(|n| (first..=last).contains(n));
            if let Some(n) = pin {
                label.push_str(" · Pinned");
                if first != last {
                    let _ = write!(label, " interval {n}");
                }
            }
            let cell = Border::new().background(if selected {
                selected_background
            } else {
                background
            });
            let cell = if pick.is_some() {
                cell
            } else {
                cell.automation_name(&label)
            };
            let cell = if let Some(value) = column.peak {
                cell.content(
                    Border::new()
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .height(self.bar_height(value).max(1.0))
                        .background(if selected { selected_bar } else { bar_color }),
                )
            } else {
                cell.into()
            };
            // Overlay the baseline marker independently of the measured
            // height. A zero, or two positions in the same group, still shows it.
            let cell = if pin.is_some() {
                Grid::new().children((
                    cell,
                    Border::new()
                        .height(3.0)
                        .vertical_alignment(VerticalAlignment::Top)
                        .background(Color::rgb(255, 198, 98)),
                ))
            } else {
                cell
            };
            // Use the full column as the hit area, even for tiny readings,
            // measured zeroes and gaps. Keep the plotted height unchanged.
            let slot = Grid::new().grid_column(index as i32);
            let content = if let Some(pick) = pick {
                let pick = pick.clone();
                let (target, hint) = match interaction {
                    Interaction::Inspect(_) | Interaction::Track(..) => (
                        Some(column.target),
                        format!("Inspect interval {} in the original output", column.target),
                    ),
                    Interaction::Compare(_) if selected_interval == Some(column.target) => {
                        (None, "Clear interval selection".to_owned())
                    }
                    Interaction::Compare(_) => (
                        Some(column.target),
                        format!("Compare interval {}", column.target),
                    ),
                };
                let tooltip = title_tools::below(format!("{label}\n{hint}"));
                slot.children((
                    cell,
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(label)
                        .min_width(0.0)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(VerticalAlignment::Stretch)
                        .padding(0.0)
                        .on_click(move || {
                            let _ = pick.call(target);
                        })
                        .content("")
                        .tooltip_with(tooltip),
                ))
            } else {
                slot.children((cell.tooltip_with(title_tools::below(label)),))
            };
            KeyedView::new(index.to_string(), content)
        });
        StackPanel::new().spacing(3.0).children((
            TextBlock::new()
                .text(caption.to_owned())
                .text_wrapping(TextWrapping::Wrap),
            Border::new()
                .height(HEIGHT)
                .automation_name(format!("{side} {name} chart"))
                .content(
                    Grid::new()
                        .columns((0..values.len()).map(|_| GridLength::Star(1.0)))
                        .column_spacing(1.0)
                        .keyed_children(cells),
                ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::triage_comparison::ProcessInterval;

    fn series(reported: usize, values: &[(usize, f64)]) -> Intervals<'static> {
        Intervals::Process(ProcessIntervals {
            reported,
            complete: true,
            observations: values
                .iter()
                .map(|&(interval, cpu_percent)| ProcessInterval {
                    interval,
                    cpu_percent,
                    recorded_clock: String::new(),
                    local_time: None,
                    pid: 1,
                    stdout_line: interval,
                    text: "",
                })
                .collect(),
        })
    }

    #[test]
    fn uses_one_scale_and_aligns_missing_intervals_without_turning_them_into_zero() {
        let before = series(3, &[(1, 0.0), (3, 50.0)]);
        let after = series(2, &[(1, 50.0), (2, 200.0)]);
        let plot = Plot::new(&before, &after);
        let before = plot.values(&before);
        let after = plot.values(&after);
        assert_eq!(plot.scale, 200.0);
        assert_eq!(plot.bar_height(before[2].peak.unwrap()), HEIGHT / 4.0);
        assert_eq!(plot.bar_height(after[0].peak.unwrap()), HEIGHT / 4.0);
        assert_eq!(before[0].peak, Some(0.0));
        assert_eq!((before[1].reported, before[1].peak), (1, None));
        assert_eq!((after[2].reported, after[2].peak), (0, None));
        assert_eq!(before[0].target, 1); // a measured zero
        assert_eq!(before[1].target, 2); // a gap
        assert_eq!(after[2].target, 3); // outside this report
    }

    #[test]
    fn grouped_columns_use_each_sides_peak_and_the_correct_tie_rule() {
        let a = series(81, &[(1, 91.0), (2, 91.0), (3, 1.0)]);
        let b = series(4, &[(1, 0.0), (3, 1.0)]);
        let plot = Plot::new(&a, &b);
        let left = plot.values(&a);
        let right = plot.values(&b);
        assert_eq!((left[0].target, right[0].target), (1, 3));
        assert_eq!(right[1].target, 4);
        assert_eq!(right[2].target, 7);
        assert_eq!(right[26].target, 79);

        use w11term::triage_comparison::{MetricInterval, MetricIntervals};
        let idle = Intervals::Metric(MetricIntervals {
            metric: TriageMetric::SystemIoWait,
            subject: None,
            unit: "%",
            reported: 81,
            complete: true,
            mean: Some(0.0),
            observations: [1, 2]
                .map(|interval| MetricInterval {
                    interval,
                    value: 0.0,
                    stdout_line: interval + 2,
                    text: "",
                    peak: interval == 2,
                })
                .into(),
        });
        assert_eq!(plot.values(&idle)[0].target, 2);
        let chart = ReadingPlot::measurement("vmstat", &idle).unwrap();
        assert_eq!(chart.values.len(), 27);
        assert_eq!(chart.values[0].measurement.as_deref(), Some("0.0%"));
        assert!(chart.values[1].measurement.is_none());
        assert!(
            chart
                .caption
                .contains("Peak per group of up to 3 intervals")
        );
    }

    #[test]
    fn keeps_peak_and_coverage_when_grouping_dense_capture_intervals() {
        let before = series(81, &[(1, 10.0), (3, 90.0), (81, 25.0)]);
        let after = series(2, &[(2, 20.0)]);
        let plot = Plot::new(&before, &after);
        let before = plot.values(&before);
        let after = plot.values(&after);
        assert_eq!(plot.scale, 100.0);
        assert_eq!(plot.stride, 3);
        assert_eq!(
            [1, 3, 4, 81].map(|index| plot.column_index(index)),
            [0, 0, 1, 26]
        );
        assert_eq!(before.len(), 27);
        assert_eq!(
            (before[0].reported, before[0].observed, before[0].peak),
            (3, 2, Some(90.0))
        );
        assert_eq!(
            (after[0].reported, after[0].observed, after[0].peak),
            (2, 1, Some(20.0))
        );
        assert_eq!(before.last().unwrap().peak, Some(25.0));
    }
}
