use super::{Inputs, check_exit_code, history, inputs, offline};
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, SecondsFormat};
use serde::Serialize;
use serde_json::json;
use std::{io::Write, process::ExitCode};
use w11term::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd,
    process_handles::{DescriptorHistory, saved::Report},
    saved::Outcome,
};

pub(crate) const VERB: &str = "check-ssh-descriptor-history";
pub(crate) const HELP: &str = concat!(
    "w11term-cli check-ssh-descriptor-history (BEFORE AFTER | COMPARISON) --max-peak-increase N ",
    "[--min-samples N] [--output-file PATH]\n",
    "Exit 0 passes, exit 2 exceeds the limit, and exit 1 is inconclusive or an error."
);

#[derive(Serialize)]
struct Peak {
    count: u32,
    sampled_at: String,
    seconds_before_latest_interval: u64,
    lower_bound: bool,
}

#[derive(Serialize)]
struct Coverage {
    complete_samples: usize,
    partial_samples: usize,
    missing_buckets: usize,
    peak: Option<Peak>,
    #[serde(skip_serializing_if = "Option::is_none")]
    termination: Option<ProcessRecordingEnd>,
}

impl Coverage {
    fn summarize(history: &DescriptorHistory) -> Result<Self> {
        let samples = history
            .buckets
            .iter()
            .enumerate()
            .filter_map(|(index, bucket)| Some((index, bucket.as_ref()?)));
        let complete_samples = samples
            .clone()
            .filter(|(_, sample)| sample.usage.complete)
            .count();
        let partial_samples = samples.clone().count() - complete_samples;
        let peak = samples
            .max_by_key(|(_, sample)| sample.usage.count)
            .map(|(index, sample)| {
                Ok::<_, anyhow::Error>(Peak {
                    count: sample.usage.count,
                    sampled_at: sample
                        .sample_time()?
                        .with_timezone(&Local)
                        .to_rfc3339_opts(SecondsFormat::Millis, false),
                    seconds_before_latest_interval: (HISTORY_SLOTS - 1 - index) as u64
                        * HISTORY_INTERVAL.as_secs(),
                    lower_bound: partial_samples > 0,
                })
            })
            .transpose()?;
        Ok(Self {
            complete_samples,
            partial_samples,
            missing_buckets: HISTORY_SLOTS - complete_samples - partial_samples,
            peak,
            termination: history.termination,
        })
    }
}

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let mut options = flags.iter();
    let mut maximum = None;
    let mut minimum_samples = None;
    let mut output_file = None;
    while let Some(flag) = options.next() {
        let target = match flag.as_str() {
            "--max-peak-increase" => &mut maximum,
            "--min-samples" => &mut minimum_samples,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            options
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let maximum = maximum
        .context("Specify --max-peak-increase")?
        .parse::<u32>()
        .context("--max-peak-increase requires a nonnegative integer")?;
    let minimum_samples = match minimum_samples {
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|minimum| (1..=HISTORY_SLOTS).contains(minimum))
            .with_context(|| format!("--min-samples requires a count from 1 to {HISTORY_SLOTS}"))?,
        None => history::DEFAULT_MIN_SAMPLES,
    };
    let report = match after {
        Some(after) => Report::compare([before, after])?,
        None => Report::open(before)?,
    };
    let baseline = report
        .baseline
        .as_ref()
        .context("Choose two handle snapshots or a saved handle comparison")?;
    let before = baseline
        .descriptor_history
        .as_deref()
        .map(Coverage::summarize)
        .transpose()?;
    let after = report
        .current
        .descriptor_history
        .as_deref()
        .map(Coverage::summarize)
        .transpose()?;
    let boot_id = baseline
        .boot_id()
        .zip(report.current.boot_id())
        .filter(|(before, after)| before == after)
        .map(|(boot_id, _)| boot_id);
    let (outcome, reason, increase) = evaluate(
        before.as_ref().zip(after.as_ref()),
        boot_id,
        maximum,
        minimum_samples,
    );
    let result = json!({
        "kind": "w11term-ssh-descriptor-history-check",
        "schema_version": 1,
        "endpoint": {"host": report.endpoint.host, "user": report.endpoint.user, "port": report.endpoint.port},
        "process": {"pid": report.pid, "start_time_ticks": report.start_time_ticks, "boot_id": boot_id},
        "interval_seconds": HISTORY_INTERVAL.as_secs(),
        "maximum_peak_increase": maximum,
        "minimum_complete_samples": minimum_samples,
        "before": before,
        "after": after,
        "minimum_observed_peak_increase": increase,
        "outcome": outcome,
        "reason": reason,
    });
    offline::write_report(stdout, output_file, |mut output| {
        serde_json::to_writer_pretty(&mut output, &result).map_err(std::io::Error::other)?;
        writeln!(output)?;
        output.flush()
    })?;
    Ok(check_exit_code(outcome))
}

fn evaluate(
    coverage: Option<(&Coverage, &Coverage)>,
    boot_id: Option<&str>,
    maximum: u32,
    minimum_samples: usize,
) -> (Outcome, Option<&'static str>, Option<u32>) {
    let Some((before, after)) = coverage else {
        return (Outcome::Inconclusive, Some("missing-history"), None);
    };
    if boot_id.is_none() {
        return (Outcome::Inconclusive, Some("unknown-boot"), None);
    }
    if before.complete_samples.min(after.complete_samples) < minimum_samples {
        return (
            Outcome::Inconclusive,
            Some("insufficient-complete-samples"),
            None,
        );
    }
    if before.partial_samples > 0 {
        return (Outcome::Inconclusive, Some("partial-before"), None);
    }
    let Some((before_peak, after_peak)) = before.peak.as_ref().zip(after.peak.as_ref()) else {
        return (
            Outcome::Inconclusive,
            Some("insufficient-complete-samples"),
            None,
        );
    };
    let increase = after_peak.count.saturating_sub(before_peak.count);
    if increase > maximum {
        (Outcome::Exceeded, None, Some(increase))
    } else if after.partial_samples > 0 {
        (Outcome::Inconclusive, Some("partial-after"), Some(increase))
    } else {
        (Outcome::Passed, None, Some(increase))
    }
}
