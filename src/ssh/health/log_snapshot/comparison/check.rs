use super::{
    Capture, Category, Comparison, FirstDifference, Input, Query, Row, SORT_GROUPS, Sorter,
    StepSpan, StepTiming, TransferCancel, grouping, json,
};
use crate::ssh::health::saved::Outcome;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write};

#[derive(Clone, Copy, Default)]
pub struct Limits {
    pub max_new: Option<usize>,
    pub max_increase: Option<usize>,
    pub max_missing: Option<usize>,
    pub max_decrease: Option<usize>,
    pub max_delay_ms: Option<u64>,
    pub max_step_delay_ms: Option<u64>,
    pub require_same_order: bool,
}

impl Limits {
    pub fn validate(self) -> Result<()> {
        ensure!(
            [
                self.max_new,
                self.max_increase,
                self.max_missing,
                self.max_decrease
            ]
            .iter()
            .any(Option::is_some)
                || self.max_delay_ms.is_some()
                || self.max_step_delay_ms.is_some()
                || self.require_same_order,
            "Specify at least one SSH log limit"
        );
        Ok(())
    }
}

#[derive(Serialize)]
pub struct CheckReport<'a> {
    kind: &'static str,
    version: u8,
    pub outcome: Outcome,
    before: Value,
    after: Value,
    incomplete_sources: Vec<&'static str>,
    allow_partial: bool,
    filter: Option<Value>,
    grouping_regex: Option<&'a str>,
    matched_changes: usize,
    largest_increase: Option<LargestIncrease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    largest_decrease: Option<LargestDecrease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_entry_timing: Option<TimingCoverage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_order: Option<OrderCoverage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_timing: Option<StepCoverage>,
    checks: Vec<Evaluation>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OrderCoverage {
    NoMatches,
    OversizedLines,
    Equal {
        matched_pairs: usize,
    },
    Different {
        matched_pairs: usize,
        before_line: Option<usize>,
        after_line: Option<usize>,
    },
}

impl OrderCoverage {
    fn measure(
        model: &Comparison,
        query: &Query,
        swapped: bool,
        cancel: &TransferCancel,
    ) -> Result<(Self, StepCoverage)> {
        // A skipped entry could be anywhere in the sequence, even between two matches.
        if model.captures.iter().any(|capture| capture.skipped != 0) {
            return Ok((Self::OversizedLines, StepCoverage::default()));
        }
        let report = FirstDifference::from_comparison(model, query, swapped, cancel)?;
        let matched_pairs = report.matched_pairs;
        let order = if !report.equal {
            Self::Different {
                matched_pairs,
                before_line: report.before.entry.map(|entry| entry.line),
                after_line: report.after.entry.map(|entry| entry.line),
            }
        } else if matched_pairs == 0 {
            Self::NoMatches
        } else {
            Self::Equal { matched_pairs }
        };
        Ok((order, report.step_timing.into()))
    }

    fn observed(&self) -> Option<u64> {
        match self {
            Self::Equal { .. } => Some(0),
            Self::Different { .. } => Some(1),
            Self::NoMatches | Self::OversizedLines => None,
        }
    }
}

// Step checks can run on every build. Keep their evidence to line numbers
// and durations, without echoing the contents of otherwise unchanged logs.
#[derive(Default, Serialize)]
struct StepCoverage {
    comparable_steps: usize,
    missing_timestamps: usize,
    reversed_timestamps: usize,
    largest_delay: Option<StepDelay>,
}

#[derive(Serialize)]
struct StepDelay {
    step: usize,
    before: StepSpan,
    after: StepSpan,
    delay_ms: u64,
}

impl From<StepTiming> for StepCoverage {
    fn from(timing: StepTiming) -> Self {
        Self {
            comparable_steps: timing.comparable_steps,
            missing_timestamps: timing.missing_timestamps,
            reversed_timestamps: timing.reversed_timestamps,
            largest_delay: timing.largest_delay.map(|change| StepDelay {
                step: change.step,
                before: change.before,
                after: change.after,
                delay_ms: change.delta_ms.unsigned_abs(),
            }),
        }
    }
}

impl StepCoverage {
    fn observed(&self) -> Option<u64> {
        (self.comparable_steps > 0)
            .then(|| self.largest_delay.as_ref().map_or(0, |step| step.delay_ms))
    }
}

#[derive(Serialize)]
struct LargestIncrease {
    #[serde(flatten)]
    change: CountChange,
    increase: usize,
}

#[derive(Serialize)]
struct LargestDecrease {
    #[serde(flatten)]
    change: CountChange,
    decrease: usize,
}

#[derive(Serialize)]
struct CountChange {
    message: String,
    before_count: usize,
    after_count: usize,
    #[serde(flatten)]
    lines: super::LineNumbers,
}

#[derive(Serialize)]
struct Evaluation {
    metric: &'static str,
    maximum: u64,
    observed: Option<u64>,
    outcome: Outcome,
}

impl Evaluation {
    fn new(metric: &'static str, maximum: u64, observed: Option<u64>, incomplete: bool) -> Self {
        let outcome = match observed {
            _ if incomplete => Outcome::Inconclusive,
            None => Outcome::Inconclusive,
            Some(value) if value > maximum => Outcome::Exceeded,
            Some(_) => Outcome::Passed,
        };
        Self {
            metric,
            maximum,
            observed,
            outcome,
        }
    }
}

#[derive(Serialize)]
struct TimingCoverage {
    ranged_captures: bool,
    comparable_messages: usize,
    unmeasurable_messages: usize,
    largest_delay: Option<LargestDelay>,
}

#[derive(Serialize)]
struct LargestDelay {
    message: String,
    before_line: usize,
    after_line: usize,
    before_ms: i64,
    after_ms: i64,
    delay_ms: u64,
}

impl TimingCoverage {
    fn measure(
        comparison: &Comparison,
        sides: [usize; 2],
        filter: Option<&regex::Regex>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let mut coverage = Self {
            ranged_captures: comparison.timing_table().is_some(),
            comparable_messages: 0,
            unmeasurable_messages: 0,
            largest_delay: None,
        };
        if !coverage.ranged_captures {
            return Ok(coverage);
        }
        // The comparison view keeps timing shifts. The check also needs equal
        // timings and shared messages whose first entries have no usable stamp.
        let grouping = comparison
            .grouping
            .as_deref()
            .map(grouping::compile)
            .transpose()?;
        let mut sorter = Sorter::default();
        for (side, capture) in comparison.captures.iter().enumerate() {
            sorter.read(
                Input::reopen(capture)?,
                side,
                SORT_GROUPS,
                grouping.as_ref(),
                filter,
                cancel,
            )?;
        }
        sorter.finish(cancel, |row| {
            coverage.record(row, sides);
            Ok(())
        })?;
        Ok(coverage)
    }

    fn record(&mut self, row: Row, sides: [usize; 2]) {
        let [before_line, after_line] = sides.map(|side| row.occurrences.first[side]);
        if before_line == 0 || after_line == 0 {
            return;
        }
        let Some(timing) = row.occurrences.first_timing(sides) else {
            self.unmeasurable_messages += 1;
            return;
        };
        self.comparable_messages += 1;
        if let Ok(delay_ms) = u64::try_from(timing.delta_ms())
            && delay_ms > 0
            && self
                .largest_delay
                .as_ref()
                .is_none_or(|largest| delay_ms > largest.delay_ms)
        {
            self.largest_delay = Some(LargestDelay {
                message: row.message,
                before_line,
                after_line,
                before_ms: timing.before_ms,
                after_ms: timing.after_ms,
                delay_ms,
            });
        }
    }

    fn observed(&self) -> Option<u64> {
        (self.comparable_messages > 0)
            .then(|| self.largest_delay.as_ref().map_or(0, |row| row.delay_ms))
    }
}

impl CheckReport<'_> {
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Comparison {
    pub fn check(
        &self,
        filter: &Query,
        swapped: bool,
        limits: Limits,
        allow_partial: bool,
        cancel: &TransferCancel,
    ) -> Result<CheckReport<'_>> {
        limits.validate()?;
        let pattern = (!filter.text.is_empty())
            .then(|| filter.compile().context("Invalid message filter"))
            .transpose()?;
        let sides = if swapped { [1, 0] } else { [0, 1] };
        let mut matched_changes = 0;
        let mut new_messages = 0;
        let mut missing_messages = 0;
        let track_decrease = limits.max_missing.is_some() || limits.max_decrease.is_some();
        let mut largest_increase = None;
        let mut largest_decrease = None;
        for category in Category::ALL {
            self.table(category).visit(cancel, |row| {
                if pattern
                    .as_ref()
                    .is_some_and(|pattern| !pattern.is_match(&row.message))
                {
                    return Ok(());
                }
                matched_changes += 1;
                let counts = sides.map(|side| row.occurrences.count[side]);
                let [before_count, after_count] = counts;
                new_messages += usize::from(before_count == 0);
                missing_messages += usize::from(after_count == 0);
                if after_count > before_count {
                    record_largest(&mut largest_increase, row, sides, counts);
                } else if track_decrease && after_count < before_count {
                    record_largest(&mut largest_decrease, row, sides, counts);
                }
                Ok(())
            })?;
        }
        let [before_capture, after_capture] = sides.map(|side| &self.captures[side]);
        let incomplete_sources = [("before", before_capture), ("after", after_capture)]
            .into_iter()
            .filter_map(|(name, capture)| incomplete(capture).then_some(name))
            .collect::<Vec<_>>();
        let incomplete = !allow_partial && !incomplete_sources.is_empty();
        let increase = largest_increase.as_ref().map_or(0, |(amount, _)| *amount);
        let decrease = largest_decrease.as_ref().map_or(0, |(amount, _)| *amount);
        let mut checks: Vec<_> = [
            ("new_messages", limits.max_new, new_messages),
            ("largest_count_increase", limits.max_increase, increase),
            ("missing_messages", limits.max_missing, missing_messages),
            ("largest_count_decrease", limits.max_decrease, decrease),
        ]
        .into_iter()
        .filter_map(|(metric, limit, observed)| {
            Some(Evaluation::new(
                metric,
                limit? as u64,
                Some(observed as u64),
                incomplete,
            ))
        })
        .collect();
        let first_entry_timing = if let Some(maximum) = limits.max_delay_ms {
            let coverage = TimingCoverage::measure(self, sides, pattern.as_ref(), cancel)
                .context("Measuring first-entry timing")?;
            checks.push(Evaluation::new(
                "largest_first_entry_delay_ms",
                maximum,
                coverage.observed(),
                incomplete || (!allow_partial && coverage.unmeasurable_messages != 0),
            ));
            Some(coverage)
        } else {
            None
        };
        let mut step_timing = None;
        let message_order = if limits.require_same_order || limits.max_step_delay_ms.is_some() {
            let (coverage, steps) = OrderCoverage::measure(self, filter, swapped, cancel)
                .context("Checking SSH log message order")?;
            if limits.require_same_order {
                checks.push(Evaluation::new(
                    "order_mismatch",
                    0,
                    coverage.observed(),
                    incomplete,
                ));
            }
            if let Some(maximum) = limits.max_step_delay_ms {
                let partial = !matches!(coverage, OrderCoverage::Equal { .. })
                    || steps.missing_timestamps != 0
                    || steps.reversed_timestamps != 0;
                checks.push(Evaluation::new(
                    "largest_step_delay_ms",
                    maximum,
                    steps.observed(),
                    incomplete || (!allow_partial && partial),
                ));
                step_timing = Some(steps);
            }
            Some(coverage)
        } else {
            None
        };
        let outcome = if checks
            .iter()
            .any(|check| check.outcome == Outcome::Inconclusive)
        {
            Outcome::Inconclusive
        } else if checks
            .iter()
            .any(|check| check.outcome == Outcome::Exceeded)
        {
            Outcome::Exceeded
        } else {
            Outcome::Passed
        };
        Ok(CheckReport {
            kind: "w11term-ssh-log-check",
            version: 1,
            outcome,
            before: json::capture_metadata(before_capture),
            after: json::capture_metadata(after_capture),
            incomplete_sources,
            allow_partial,
            filter: json::filter_metadata(filter),
            grouping_regex: self.grouping.as_deref(),
            matched_changes,
            largest_increase: largest_increase
                .map(|(increase, change)| LargestIncrease { change, increase }),
            largest_decrease: largest_decrease
                .map(|(decrease, change)| LargestDecrease { change, decrease }),
            first_entry_timing,
            message_order,
            step_timing,
            checks,
        })
    }
}

fn record_largest(
    largest: &mut Option<(usize, CountChange)>,
    row: Row,
    sides: [usize; 2],
    [before_count, after_count]: [usize; 2],
) {
    let amount = before_count.abs_diff(after_count);
    if largest.as_ref().is_none_or(|(current, change)| {
        amount > *current || (amount == *current && row.message < change.message)
    }) {
        *largest = Some((
            amount,
            CountChange {
                message: row.message,
                before_count,
                after_count,
                lines: row.occurrences.line_numbers(sides),
            },
        ));
    }
}

fn incomplete(capture: &Capture) -> bool {
    capture.header.dropped != 0 || capture.skipped != 0 || capture.header.shortened
}
