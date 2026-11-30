use super::*;

const HEIGHT: f64 = 48.0;
const MAX_COLUMNS: usize = 40;

pub(super) fn view(
    before: &ProcessIntervals<'_>,
    after: &ProcessIntervals<'_>,
    selected: Option<usize>,
) -> View {
    let plot = Plot::new(before, after);
    if plot.intervals == 0 {
        return View::empty();
    }
    let selected_column = selected.map(|interval| plot.column_index(interval));
    let mut sections = vec![
        detail("scale", format!("Shared CPU scale 0–{:.0}%", plot.scale)),
        KeyedView::new(
            "charts",
            columns(
                plot.chart(
                    SIDES[0],
                    before,
                    [Color::rgb(96, 165, 230), Color::rgb(197, 226, 255)],
                    selected_column,
                ),
                plot.chart(
                    SIDES[1],
                    after,
                    [Color::rgb(120, 193, 152), Color::rgb(188, 238, 207)],
                    selected_column,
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

struct Plot {
    intervals: usize,
    stride: usize,
    scale: f64,
}

#[derive(Default)]
struct Column {
    reported: usize,
    observed: usize,
    peak: Option<f64>,
}

impl Plot {
    fn new(before: &ProcessIntervals<'_>, after: &ProcessIntervals<'_>) -> Self {
        let intervals = before.reported.max(after.reported);
        let scale = before
            .observations
            .iter()
            .chain(&after.observations)
            .map(|observation| observation.cpu_percent)
            .fold(100.0, f64::max)
            .ceil();
        Self {
            intervals,
            stride: intervals.div_ceil(MAX_COLUMNS).max(1),
            scale,
        }
    }

    fn values(&self, series: &ProcessIntervals<'_>) -> Vec<Column> {
        let mut columns: Vec<_> = (0..self.intervals.div_ceil(self.stride))
            .map(|column| Column {
                reported: series
                    .reported
                    .saturating_sub(column * self.stride)
                    .min(self.stride),
                ..Column::default()
            })
            .collect();
        for observation in &series.observations {
            let column = &mut columns[self.column_index(observation.interval)];
            column.observed += 1;
            column.peak = Some(column.peak.map_or(observation.cpu_percent, |peak| {
                peak.max(observation.cpu_percent)
            }));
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
        series: &ProcessIntervals<'_>,
        [bar_color, selected_bar]: [Color; 2],
        selected_column: Option<usize>,
    ) -> View {
        let values = self.values(series);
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
                    NOT_OBSERVED.into(),
                    Color::rgb(35, 35, 38),
                    Color::rgb(64, 67, 78),
                ),
                (reported, Some(value)) => {
                    let status = if first == last {
                        format!("{value:.1}% CPU")
                    } else {
                        format!(
                            "Peak {value:.1}% CPU · {} of {reported} reported intervals observed",
                            column.observed
                        )
                    };
                    (status, Color::rgb(48, 48, 52), Color::rgb(78, 81, 94))
                }
            };
            let selected = selected_column == Some(index);
            let selection = if selected { " · Selected" } else { "" };
            let label = format!("{interval} · {status}{selection}");
            let cell = Border::new()
                .grid_column(index as i32)
                .background(if selected {
                    selected_background
                } else {
                    background
                })
                .automation_name(&label);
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
            KeyedView::new(
                index.to_string(),
                cell.tooltip_with(title_tools::below(label)),
            )
        });
        StackPanel::new().spacing(3.0).children((
            TextBlock::new().text(side),
            Border::new()
                .height(HEIGHT)
                .automation_name(format!("{side} process CPU chart"))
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

    fn series(reported: usize, values: &[(usize, f64)]) -> ProcessIntervals<'static> {
        ProcessIntervals {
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
        }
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
