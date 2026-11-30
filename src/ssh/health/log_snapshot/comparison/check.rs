use super::{Capture, Category, Comparison, Query, Row, TransferCancel, json};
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
            .any(Option::is_some),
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
    checks: Vec<Evaluation>,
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
    before_line: Option<usize>,
    after_line: Option<usize>,
}

#[derive(Serialize)]
struct Evaluation {
    metric: &'static str,
    maximum: usize,
    observed: usize,
    outcome: Outcome,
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
        let inconclusive = !allow_partial && !incomplete_sources.is_empty();
        let increase = largest_increase.as_ref().map_or(0, |(amount, _)| *amount);
        let decrease = largest_decrease.as_ref().map_or(0, |(amount, _)| *amount);
        let checks: Vec<_> = [
            ("new_messages", limits.max_new, new_messages),
            ("largest_count_increase", limits.max_increase, increase),
            ("missing_messages", limits.max_missing, missing_messages),
            ("largest_count_decrease", limits.max_decrease, decrease),
        ]
        .into_iter()
        .filter_map(|(metric, limit, observed)| {
            let maximum = limit?;
            let outcome = if inconclusive {
                Outcome::Inconclusive
            } else if observed > maximum {
                Outcome::Exceeded
            } else {
                Outcome::Passed
            };
            Some(Evaluation {
                metric,
                maximum,
                observed,
                outcome,
            })
        })
        .collect();
        let outcome = if inconclusive {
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
        let [before_line, after_line] = sides.map(|side| {
            let line = row.occurrences.first[side];
            (line != 0).then_some(line)
        });
        *largest = Some((
            amount,
            CountChange {
                message: row.message,
                before_count,
                after_count,
                before_line,
                after_line,
            },
        ));
    }
}

fn incomplete(capture: &Capture) -> bool {
    capture.header.dropped != 0 || capture.skipped != 0 || capture.header.shortened
}
