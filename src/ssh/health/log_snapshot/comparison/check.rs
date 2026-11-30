use super::{Capture, Category, Comparison, Query, TransferCancel, json};
use crate::ssh::health::saved::Outcome;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write};

#[derive(Clone, Copy, Default)]
pub struct Limits {
    pub max_new: Option<usize>,
    pub max_increase: Option<usize>,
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
    checks: Vec<Evaluation>,
}

#[derive(Serialize)]
struct LargestIncrease {
    message: String,
    before_count: usize,
    after_count: usize,
    increase: usize,
    before_line: Option<usize>,
    after_line: usize,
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
        ensure!(
            limits.max_new.is_some() || limits.max_increase.is_some(),
            "Specify at least one SSH log limit"
        );
        let pattern = (!filter.text.is_empty())
            .then(|| filter.compile().context("Invalid message filter"))
            .transpose()?;
        let [before, after] = if swapped { [1, 0] } else { [0, 1] };
        let mut matched_changes = 0;
        let mut new_messages = 0;
        let mut largest: Option<LargestIncrease> = None;
        for category in Category::ALL {
            self.table(category).visit(cancel, |row| {
                if pattern
                    .as_ref()
                    .is_some_and(|pattern| !pattern.is_match(&row.message))
                {
                    return Ok(());
                }
                matched_changes += 1;
                let [before_count, after_count] =
                    [before, after].map(|side| row.occurrences.count[side]);
                new_messages += usize::from(before_count == 0);
                let increase = after_count.saturating_sub(before_count);
                if increase > 0
                    && largest.as_ref().is_none_or(|previous| {
                        increase > previous.increase
                            || (increase == previous.increase && row.message < previous.message)
                    })
                {
                    let [before_line, after_line] =
                        [before, after].map(|side| row.occurrences.first[side]);
                    largest = Some(LargestIncrease {
                        message: row.message,
                        before_count,
                        after_count,
                        increase,
                        before_line: (before_line != 0).then_some(before_line),
                        after_line,
                    });
                }
                Ok(())
            })?;
        }
        let [before_capture, after_capture] = [before, after].map(|side| &self.captures[side]);
        let incomplete_sources = [("before", before_capture), ("after", after_capture)]
            .into_iter()
            .filter_map(|(name, capture)| incomplete(capture).then_some(name))
            .collect::<Vec<_>>();
        let inconclusive = !allow_partial && !incomplete_sources.is_empty();
        let increase = largest.as_ref().map_or(0, |row| row.increase);
        let checks: Vec<_> = [
            ("new_messages", limits.max_new, new_messages),
            ("largest_count_increase", limits.max_increase, increase),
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
            largest_increase: largest,
            checks,
        })
    }
}

fn incomplete(capture: &Capture) -> bool {
    capture.header.dropped != 0 || capture.skipped != 0 || capture.header.shortened
}
