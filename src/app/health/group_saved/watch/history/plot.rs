use super::*;
use w11term::{
    diagnostic_text::bytes,
    ssh::health::group::comparison::{HostDeltas, Limits},
};

const HEIGHT: f64 = 72.0;
const PADDING: f64 = 4.0;
const MARK: f64 = 2.0;

#[derive(Clone, Copy)]
pub enum Metric {
    Cpu,
    Ram,
    Load,
}

impl Metric {
    pub(super) const ALL: [Self; 3] = [Self::Cpu, Self::Ram, Self::Load];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Ram => "RAM used",
            Self::Load => "1 min load",
        }
    }

    pub(super) fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Ram => 1,
            Self::Load => 2,
        }
    }

    fn value(self, sample: HostDeltas) -> Option<f64> {
        match self {
            Self::Cpu => sample.cpu_percent_points.map(f64::from),
            Self::Ram => Some(sample.memory_used_bytes as f64),
            Self::Load => Some(sample.load_one_minute),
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
        }
    }

    fn format(self, value: f64) -> String {
        match self {
            Self::Cpu => format!("{value:+.2} pp"),
            Self::Ram => {
                let sign = if value < 0.0 { "−" } else { "+" };
                format!("{sign}{}", bytes(value.abs() as u64))
            }
            Self::Load => format!("{value:+.3}"),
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
        Self::ALL
            .into_iter()
            .find(|metric| available[metric.index()] && metric.limit(history.limits).is_some())
            .or_else(|| {
                Self::ALL
                    .into_iter()
                    .find(|metric| available[metric.index()])
            })
            .or_else(|| {
                Self::ALL
                    .into_iter()
                    .find(|metric| metric.limit(history.limits).is_some())
            })
            .unwrap_or(Self::Cpu)
    }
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
    let observed = points.iter().flatten().count();
    let limit = metric.limit(history.limits);
    let limit_caption = limit.map_or_else(
        || "No policy limit for this metric".into(),
        |value| format!("Policy limit · {}", metric.format(value)),
    );
    let Some((min, max)) = points.iter().copied().flatten().fold(None, |range, value| {
        Some(range.map_or((value, value), |(min, max): (f64, f64)| {
            (min.min(value), max.max(value))
        }))
    }) else {
        return StackPanel::new().spacing(4.0).children((
            caption("No readings in the recorded rounds"),
            caption(&limit_caption),
        ));
    };

    let scale = Scale::new(min, max, limit);
    let baseline = scale.y(0.0);
    let limit_line = limit.map_or_else(View::empty, |value| {
        mark(scale.y(value) - 0.5, 1.0, Color::rgb(254, 192, 106)).into()
    });
    let bars = points.iter().enumerate().map(|(column, point)| {
        let cell = Border::new().grid_column(column as i32);
        let cell = if let Some(value) = point {
            let value = *value;
            let (top, height) = scale.bar(value);
            let color = if value < 0.0 {
                Color::rgb(172, 167, 243)
            } else {
                Color::rgb(91, 207, 215)
            };
            cell.background(Color::rgb(39, 43, 50))
                .content(mark(top, height, color))
        } else {
            cell.into()
        };
        KeyedView::new(column, cell)
    });
    let plot = Border::new()
        .height(HEIGHT)
        .background(Color::rgb(30, 33, 41))
        .automation_name(format!("{} change by watch round", metric.label()))
        .content(
            Grid::new().children((
                Grid::new()
                    .columns(points.iter().map(|_| GridLength::Star(1.0)))
                    .column_spacing(1.0)
                    .keyed_children(bars),
                mark(baseline - 0.5, 1.0, Color::rgb(160, 167, 181)),
                limit_line,
            )),
        );
    let range = if min == max {
        metric.format(min)
    } else {
        format!("{} to {}", metric.format(min), metric.format(max))
    };
    StackPanel::new().spacing(4.0).max_width(560.0)
        .horizontal_alignment(HorizontalAlignment::Left)
        .children((
            caption(&format!("{observed} of {} readings · {range}", points.len())),
            plot,
            caption(&limit_caption),
            caption(if limit == Some(0.0) {
                "Rounds run left to right. The amber line is both the baseline and the limit. Blank columns have no reading."
            } else if limit.is_some() {
                "Rounds run left to right. Gray marks the baseline, amber marks the limit, and blank columns have no reading."
            } else {
                "Rounds run left to right. Gray marks the baseline. Blank columns have no reading."
            }),
        ))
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
    fn zero_has_a_visible_mark_and_missing_cpu_stays_unmeasured() {
        let scale = Scale::new(0.0, 0.0, Some(0.0));
        assert_eq!(scale.bar(0.0), (HEIGHT / 2.0 - MARK / 2.0, MARK));
        let sample = HostDeltas {
            cpu_percent_points: None,
            memory_used_bytes: 0,
            load_one_minute: 0.0,
        };
        assert_eq!(Metric::Cpu.value(sample), None);
        assert_eq!(Metric::Ram.value(sample), Some(0.0));
    }
}
