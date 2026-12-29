use super::*;
use w11term::{
    diagnostic_text::bytes,
    ssh::health::group::comparison::{HostDeltas, Limits},
};

const HEIGHT: f64 = 72.0;
const PADDING: f64 = 4.0;
const MARK: f64 = 2.0;

#[derive(Clone, Copy)]
pub(in crate::app::health::group_saved) struct TimeAxis<'a> {
    pub columns: &'a [GridLength],
    pub positions: &'a [usize],
    pub selected: Option<usize>,
    pub cursor: usize,
}

enum Axis<'a> {
    Rounds {
        columns: usize,
        selected: Option<usize>,
    },
    Elapsed(TimeAxis<'a>),
}

#[derive(Clone, Copy)]
pub enum Metric {
    Cpu,
    Ram,
    Load,
    RootDrop,
    InodeDrop,
}

impl Metric {
    pub(in crate::app::health::group_saved) const ALL: [Self; 5] = [
        Self::Cpu,
        Self::Ram,
        Self::Load,
        Self::RootDrop,
        Self::InodeDrop,
    ];

    pub(in crate::app::health::group_saved) fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Ram => "RAM used",
            Self::Load => "1 min load",
            Self::RootDrop => "Root (/) space drop",
            Self::InodeDrop => "Root (/) inode drop",
        }
    }

    pub(in crate::app::health::group_saved) fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Ram => 1,
            Self::Load => 2,
            Self::RootDrop => 3,
            Self::InodeDrop => 4,
        }
    }

    pub(in crate::app::health::group_saved) fn review_value(
        self,
        sample: HostDeltas,
    ) -> Option<String> {
        if matches!(self, Self::InodeDrop) {
            return sample.root_free_inodes.map(|delta| inode_count(-delta));
        }
        self.value(sample).map(|value| self.format(value))
    }

    fn value(self, sample: HostDeltas) -> Option<f64> {
        match self {
            Self::Cpu => sample.cpu_percent_points.map(f64::from),
            Self::Ram => Some(sample.memory_used_bytes as f64),
            Self::Load => Some(sample.load_one_minute),
            // Positive bars consume space. A negative drop means the host freed space.
            Self::RootDrop => sample.root_available_bytes.map(|delta| -delta as f64),
            Self::InodeDrop => sample.root_free_inodes.map(|delta| (-delta) as f64),
        }
        .filter(|value| value.is_finite())
    }

    fn limit(self, limits: Limits) -> Option<f64> {
        match self {
            Self::Cpu => limits
                .cpu_increase_hundredths_pp
                .map(|value| f64::from(value) / 100.0),
            Self::Ram => limits.memory_used_increase_bytes.map(|value| value as f64),
            Self::Load => limits
                .load_increase_thousandths
                .map(|value| value as f64 / 1000.0),
            Self::RootDrop => limits.root_available_drop_bytes.map(|bytes| bytes as f64),
            Self::InodeDrop => limits.root_free_drop_inodes.map(|count| count as f64),
        }
    }

    fn format(self, value: f64) -> String {
        match self {
            Self::Cpu => format!("{value:+.2} pp"),
            Self::Ram | Self::RootDrop => {
                let sign = if value < 0.0 { "−" } else { "+" };
                format!("{sign}{}", bytes(value.abs() as u64))
            }
            Self::Load => format!("{value:+.3}"),
            // The overview uses floating point for the shared chart scale.
            // Keep the exact integer in the selected round and policy caption.
            Self::InodeDrop if value.abs() >= (1_u64 << 53) as f64 => format!("≈{value:+.6e}"),
            Self::InodeDrop => inode_count(value as i128),
        }
    }

    fn values(self, history: &HostHistory<'_>) -> impl Iterator<Item = Option<f64>> {
        history
            .rounds
            .iter()
            .map(move |round| self.value(round.host?.deltas()?))
    }

    pub(super) fn initial(history: &HostHistory<'_>) -> Self {
        let available = Self::ALL.map(|metric| metric.values(history).any(|value| value.is_some()));
        Self::preferred(
            available,
            Self::ALL.map(|metric| metric.limit(history.limits).is_some()),
        )
    }

    pub(in crate::app::health::group_saved) fn initial_pair(
        inputs: [(&[Option<HostDeltas>], Limits); 2],
    ) -> Self {
        let available = Self::ALL.map(|metric| {
            inputs.iter().any(|(points, _)| {
                points
                    .iter()
                    .flatten()
                    .any(|&sample| metric.value(sample).is_some())
            })
        });
        let limited = Self::ALL.map(|metric| {
            inputs
                .iter()
                .any(|(_, limits)| metric.limit(*limits).is_some())
        });
        Self::preferred(available, limited)
    }

    fn preferred(available: [bool; Self::ALL.len()], limited: [bool; Self::ALL.len()]) -> Self {
        Self::ALL
            .into_iter()
            .find(|metric| available[metric.index()] && limited[metric.index()])
            .or_else(|| {
                Self::ALL
                    .into_iter()
                    .find(|metric| available[metric.index()])
            })
            .or_else(|| Self::ALL.into_iter().find(|metric| limited[metric.index()]))
            .unwrap_or(Self::Cpu)
    }
}

fn inode_count(value: i128) -> String {
    let sign = if value < 0 { "−" } else { "+" };
    format!("{sign}{}", value.unsigned_abs())
}

struct Scale {
    lower: f64,
    upper: f64,
    magnitude: f64,
}

impl Scale {
    fn new(min: f64, max: f64, limit: Option<f64>) -> Self {
        let lower = min.min(0.0);
        let upper = max.max(0.0).max(limit.unwrap_or(0.0));
        let magnitude = lower.abs().max(upper);
        if magnitude == 0.0 {
            return Self {
                lower: -1.0,
                upper: 1.0,
                magnitude: 1.0,
            };
        }
        Self {
            lower: lower / magnitude,
            upper: upper / magnitude,
            magnitude,
        }
    }

    fn y(&self, value: f64) -> f64 {
        PADDING
            + (self.upper - value / self.magnitude) / (self.upper - self.lower)
                * (HEIGHT - 2.0 * PADDING)
    }

    fn bar(&self, value: f64) -> (f64, f64) {
        let baseline = self.y(0.0);
        if value == 0.0 {
            return (baseline - MARK / 2.0, MARK);
        }
        let height = (baseline - self.y(value)).abs().max(MARK);
        (
            if value > 0.0 {
                baseline - height
            } else {
                baseline
            },
            height,
        )
    }
}

pub(super) fn view(history: &HostHistory<'_>, metric: Metric) -> View {
    let points: Vec<_> = metric.values(history).collect();
    let limit = metric.limit(history.limits);
    let Some((min, max)) = range(points.iter().copied().flatten()) else {
        return StackPanel::new().spacing(4.0).children((
            caption("No readings in the recorded rounds"),
            caption(&limit_caption(history.limits, metric)),
        ));
    };
    StackPanel::new().spacing(4.0).max_width(560.0)
        .horizontal_alignment(HorizontalAlignment::Left)
        .children((
            draw(metric, &points, history.limits, &Scale::new(min, max, limit), Axis::Rounds {
                columns: points.len(),
                selected: None,
            }, ""),
            caption(if limit == Some(0.0) {
                "Rounds run left to right. The amber line is both the baseline and the limit. Blank columns have no reading."
            } else if limit.is_some() {
                "Rounds run left to right. Gray marks the baseline, amber marks the limit, and blank columns have no reading."
            } else {
                "Rounds run left to right. Gray marks the baseline. Blank columns have no reading."
            }),
        ))
}

pub(in crate::app::health::group_saved) fn compare(
    metric: Metric,
    inputs: [(&[Option<HostDeltas>], Limits); 2],
    round: usize,
    elapsed: Option<[TimeAxis<'_>; 2]>,
) -> [View; 2] {
    let [before, after] = inputs.map(|(samples, limits)| {
        let points: Vec<_> = samples
            .iter()
            .map(|sample| metric.value((*sample)?))
            .collect();
        (points, limits)
    });
    let columns = before.0.len().max(after.0.len());
    let (min, max) = range(before.0.iter().chain(&after.0).copied().flatten()).unwrap_or_default();
    let upper_limit = [before.1, after.1]
        .into_iter()
        .filter_map(|limits| metric.limit(limits))
        .reduce(f64::max);
    let scale = Scale::new(min, max, upper_limit);
    [("Before ", before, 0), ("After ", after, 1)].map(|(label, (points, limits), side)| {
        let axis = elapsed.map_or(
            Axis::Rounds {
                columns,
                selected: Some(round),
            },
            |axes| Axis::Elapsed(axes[side]),
        );
        draw(metric, &points, limits, &scale, axis, label)
    })
}

fn range(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |range, value| {
        Some(range.map_or((value, value), |(min, max): (f64, f64)| {
            (min.min(value), max.max(value))
        }))
    })
}

fn limit_caption(limits: Limits, metric: Metric) -> String {
    if let Metric::InodeDrop = metric
        && let Some(count) = limits.root_free_drop_inodes
    {
        return format!("Policy limit · +{count}");
    }
    metric.limit(limits).map_or_else(
        || "No policy limit for this metric".into(),
        |value| format!("Policy limit · {}", metric.format(value)),
    )
}

fn draw(
    metric: Metric,
    points: &[Option<f64>],
    limits: Limits,
    scale: &Scale,
    axis: Axis<'_>,
    prefix: &str,
) -> View {
    let baseline = scale.y(0.0);
    let limit_line = metric.limit(limits).map_or_else(View::empty, |value| {
        mark(scale.y(value) - 0.5, 1.0, Color::rgb(254, 192, 106)).into()
    });
    let (bars, axis_name) = match axis {
        Axis::Rounds { columns, selected } => {
            (round_bars(points, scale, columns, selected), "watch round")
        }
        Axis::Elapsed(axis) => (elapsed_bars(points, scale, axis), "elapsed time"),
    };
    let plot = Border::new()
        .height(HEIGHT)
        .background(Color::rgb(30, 33, 41))
        .automation_name(format!("{prefix}{} change by {axis_name}", metric.label()))
        .content(Grid::new().children((
            bars,
            mark(baseline - 0.5, 1.0, Color::rgb(160, 167, 181)),
            limit_line,
        )));
    let coverage = range(points.iter().copied().flatten()).map_or_else(
        || "No readings in the recorded rounds".into(),
        |(min, max)| {
            let range = if min == max {
                metric.format(min)
            } else {
                format!("{} to {}", metric.format(min), metric.format(max))
            };
            format!(
                "{} of {} readings · {range}",
                points.iter().flatten().count(),
                points.len()
            )
        },
    );
    StackPanel::new().spacing(4.0).children((
        caption(&coverage),
        plot,
        caption(&limit_caption(limits, metric)),
    ))
}

fn round_bars(
    points: &[Option<f64>],
    scale: &Scale,
    columns: usize,
    selected: Option<usize>,
) -> View {
    let bars = (0..columns).map(|column| {
        let point = points.get(column).copied().flatten();
        let background = match (selected == Some(column), point.is_some()) {
            (true, _) => Color::rgb(67, 72, 86),
            (false, true) => Color::rgb(39, 43, 50),
            (false, false) => Color::rgb(30, 33, 41),
        };
        let cell = Border::new()
            .grid_column(column as i32)
            .background(background);
        let cell = if let Some(value) = point {
            let (top, height) = scale.bar(value);
            cell.content(mark(top, height, bar_color(value)))
        } else {
            cell.into()
        };
        KeyedView::new(column, cell)
    });
    Grid::new()
        .columns((0..columns).map(|_| GridLength::Star(1.0)))
        .column_spacing(1.0)
        .keyed_children(bars)
}

fn elapsed_bars(points: &[Option<f64>], scale: &Scale, axis: TimeAxis<'_>) -> View {
    let bar = |round: usize, value, width| {
        let (top, height) = scale.bar(value);
        KeyedView::new(
            round + 1,
            time_mark(axis.positions[round], top, height, width, bar_color(value)),
        )
    };
    let mut marks = vec![KeyedView::new(
        0usize,
        time_mark(axis.cursor, 0.0, HEIGHT, 2.0, Color::rgb(112, 122, 143)),
    )];
    marks.extend(
        points
            .iter()
            .enumerate()
            .filter(|(round, _)| Some(*round) != axis.selected)
            .filter_map(|(round, &point)| Some(bar(round, point?, 3.0))),
    );
    if let Some((round, value)) = axis
        .selected
        .and_then(|round| Some((round, points[round]?)))
    {
        marks.push(bar(round, value, 6.0));
    }
    Grid::new()
        .columns(axis.columns.iter().copied())
        .keyed_children(marks)
}

fn time_mark(column: usize, top: f64, height: f64, width: f64, color: Color) -> Border {
    mark(top, height, color)
        .grid_column(column as i32)
        .horizontal_alignment(HorizontalAlignment::Left)
        .width(width)
        .margin(Thickness::new(-width / 2.0, top, 0.0, 0.0))
}

fn bar_color(value: f64) -> Color {
    if value < 0.0 {
        Color::rgb(172, 167, 243)
    } else {
        Color::rgb(91, 207, 215)
    }
}

fn mark(top: f64, height: f64, color: Color) -> Border {
    Border::new()
        .vertical_alignment(VerticalAlignment::Top)
        .margin(Thickness::new(0.0, top, 0.0, 0.0))
        .height(height)
        .background(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plots_signed_changes_around_zero_and_includes_the_policy_limit() {
        let scale = Scale::new(-4.0, 3.0, Some(8.0));
        let baseline = scale.y(0.0);
        let (top, height) = scale.bar(3.0);
        assert!(top < baseline && (top + height - baseline).abs() < 1e-9);
        let (top, height) = scale.bar(-4.0);
        assert_eq!(top, baseline);
        assert!((top + height - (HEIGHT - PADDING)).abs() < 1e-9);
        assert_eq!(scale.y(8.0), PADDING);
    }

    #[test]
    fn inode_watch_uses_count_limits_keeps_gaps_and_distinguishes_recovery() {
        let mut point = HostDeltas {
            cpu_percent_points: None,
            memory_used_bytes: 0,
            root_available_bytes: None,
            root_free_inodes: None,
            load_one_minute: 0.0,
        };
        let limits = Limits {
            root_free_drop_inodes: Some(u64::MAX),
            ..Limits::default()
        };
        let metric = Metric::InodeDrop;
        assert_eq!(metric.value(point), None);
        assert_eq!(
            limit_caption(limits, metric),
            "Policy limit · +18446744073709551615"
        );
        point.root_free_inodes = Some(-9007199254740993);
        assert_eq!(metric.review_value(point).unwrap(), "+9007199254740993");
        point.root_free_inodes = Some(2);
        assert_eq!(metric.review_value(point).unwrap(), "−2");
        assert!(matches!(
            Metric::initial_pair([(&[Some(point)], limits), (&[None], limits)]),
            Metric::InodeDrop
        ));
    }

    #[test]
    fn zero_has_a_visible_mark_and_missing_cpu_stays_unmeasured() {
        let scale = Scale::new(0.0, 0.0, Some(0.0));
        assert_eq!(scale.bar(0.0), (HEIGHT / 2.0 - MARK / 2.0, MARK));
        let sample = HostDeltas {
            cpu_percent_points: None,
            memory_used_bytes: 0,
            root_available_bytes: None,
            root_free_inodes: None,
            load_one_minute: 0.0,
        };
        assert_eq!(Metric::Cpu.value(sample), None);
        assert_eq!(Metric::Ram.value(sample), Some(0.0));
        assert_eq!(Metric::RootDrop.value(sample), None);
        let loss = HostDeltas {
            root_available_bytes: Some(-2048),
            ..sample
        };
        let gain = HostDeltas {
            root_available_bytes: Some(1024),
            ..sample
        };
        assert_eq!(Metric::RootDrop.review_value(loss).unwrap(), "+2.0 KiB");
        assert_eq!(Metric::RootDrop.review_value(gain).unwrap(), "−1.0 KiB");
        let limits = Limits {
            root_available_drop_bytes: Some(2048),
            ..Limits::default()
        };
        assert_eq!(Metric::RootDrop.limit(limits), Some(2048.0));
        assert!(matches!(
            Metric::initial_pair([(&[Some(loss)], limits), (&[Some(gain)], limits)]),
            Metric::RootDrop
        ));
    }
}
