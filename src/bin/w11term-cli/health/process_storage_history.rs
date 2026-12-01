use super::{check_exit_code, history, offline};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};
use w11term::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS,
    process_io::{
        StorageDirection,
        history::{Archive, Report},
    },
    saved::Outcome,
};

pub(crate) const VERB: &str = "check-ssh-process-storage-history";
pub(crate) const HELP: &str = concat!(
    "w11term-cli check-ssh-process-storage-history (BEFORE AFTER | ARCHIVE) ",
    "[--max-read-peak-increase-bps N] [--max-write-peak-increase-bps N] ",
    "[--min-samples N] [--output-file PATH]\n",
    "Specify at least one limit in bytes per second. Exit 0 passes, exit 2 exceeds a limit, ",
    "and exit 1 is inconclusive or an error."
);

#[derive(Serialize)]
struct PeakReading {
    bytes_per_second: u64,
    sampled_at: String,
    seconds_before_latest_interval: u64,
    interval_seconds: f64,
}

#[derive(Serialize)]
struct Reading {
    measured_buckets: usize,
    peak: Option<PeakReading>,
}

impl Reading {
    fn summarize(report: &Report, direction: StorageDirection) -> Result<Self> {
        let coverage = report.coverage(direction);
        let peak = coverage
            .peak
            .map(|peak| {
                Ok::<_, anyhow::Error>(PeakReading {
                    bytes_per_second: peak.bytes_per_second,
                    sampled_at: local_stamp(peak.sample.sample_time()?),
                    seconds_before_latest_interval: peak.seconds_before_latest_interval,
                    interval_seconds: peak.sample.interval_seconds,
                })
            })
            .transpose()?;
        Ok(Self {
            measured_buckets: coverage.measured_buckets,
            peak,
        })
    }
}

#[derive(Serialize)]
struct Evaluation {
    direction: StorageDirection,
    maximum_peak_increase_bytes_per_second: u64,
    before: Reading,
    after: Reading,
    observed_peak_increase_bytes_per_second: Option<u64>,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

impl Evaluation {
    fn new(
        direction: StorageDirection,
        limit: u64,
        reports: [&Report; 2],
        min_samples: usize,
    ) -> Result<Self> {
        let [before, after] = reports.map(|report| Reading::summarize(report, direction));
        let (before, after) = (before?, after?);
        let observed = before
            .peak
            .as_ref()
            .zip(after.peak.as_ref())
            .map(|(before, after)| {
                after
                    .bytes_per_second
                    .saturating_sub(before.bytes_per_second)
            });
        let enough_samples = before.measured_buckets.min(after.measured_buckets) >= min_samples;
        let (outcome, reason) = match observed {
            Some(increase) if enough_samples => {
                let outcome = if increase > limit {
                    Outcome::Exceeded
                } else {
                    Outcome::Passed
                };
                (outcome, None)
            }
            _ => (Outcome::Inconclusive, Some("insufficient-samples")),
        };
        Ok(Self {
            direction,
            maximum_peak_increase_bytes_per_second: limit,
            before,
            after,
            observed_peak_increase_bytes_per_second: observed,
            outcome,
            reason,
        })
    }
}

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [first, rest @ ..] = args else {
        bail!("Provide two process storage I/O histories or a comparison archive");
    };
    let (after, flags) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => (Some(after), flags),
        _ => (None, rest),
    };
    ensure!(
        !first.is_empty() && !first.starts_with("--") && after.is_none_or(|path| !path.is_empty()),
        "Provide two process storage I/O histories or a comparison archive"
    );
    let mut flags = flags.iter();
    let (mut read, mut write, mut min_samples, mut output_file) = (None, None, None, None);
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--max-read-peak-increase-bps" => &mut read,
            "--max-write-peak-increase-bps" => &mut write,
            "--min-samples" => &mut min_samples,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    ensure!(
        read.is_some() || write.is_some(),
        "Specify at least one peak increase limit"
    );
    let budgets = [
        (StorageDirection::Read, "--max-read-peak-increase-bps", read),
        (
            StorageDirection::Write,
            "--max-write-peak-increase-bps",
            write,
        ),
    ]
    .into_iter()
    .filter_map(|(direction, flag, raw)| raw.map(|raw| (direction, flag, raw)))
    .map(|(direction, flag, raw)| {
        raw.parse::<u64>()
            .map(|limit| (direction, limit))
            .with_context(|| format!("{flag} requires a nonnegative integer"))
    })
    .collect::<Result<Vec<_>>>()?;
    let min_samples = min_samples.map_or(Ok(history::DEFAULT_MIN_SAMPLES), |raw| {
        raw.parse::<usize>()
            .ok()
            .filter(|count| (1..=HISTORY_SLOTS).contains(count))
            .with_context(|| format!("--min-samples requires a count from 1 to {HISTORY_SLOTS}"))
    })?;
    let [before, after] = if let Some(after) = after {
        [
            Report::open(Path::new(first))
                .context("Opening the Before process storage I/O history")?,
            Report::open(Path::new(after))
                .context("Opening the After process storage I/O history")?,
        ]
    } else {
        let archive = Archive::open(Path::new(first))
            .context("Opening the process storage comparison archive")?;
        [archive.before.history, archive.after.history]
    };
    let checks = budgets
        .into_iter()
        .map(|(direction, limit)| Evaluation::new(direction, limit, [&before, &after], min_samples))
        .collect::<Result<Vec<_>>>()?;
    let outcome = if checks
        .iter()
        .any(|check| check.outcome == Outcome::Exceeded)
    {
        Outcome::Exceeded
    } else if checks
        .iter()
        .any(|check| check.outcome == Outcome::Inconclusive)
    {
        Outcome::Inconclusive
    } else {
        Outcome::Passed
    };
    let result = json!({
        "kind": "w11term-ssh-process-storage-history-check",
        "schema_version": 1,
        "outcome": outcome,
        "bucket_seconds": HISTORY_INTERVAL.as_secs(),
        "bucket_count": HISTORY_SLOTS,
        "min_samples": min_samples,
        "before": source(&before)?,
        "after": source(&after)?,
        "checks": checks,
    });
    offline::write_report(stdout, output_file, |mut output| {
        serde_json::to_writer_pretty(&mut output, &result).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    })?;
    Ok(check_exit_code(outcome))
}

fn source(report: &Report) -> Result<Value> {
    let (host, user, port) = report.endpoint();
    let (pid, start) = report.identity();
    let mut source = json!({
        "endpoint": {"host": host, "user": user, "port": port},
        "process": {"pid": pid, "start_time_ticks": start},
        "saved_at": local_stamp(report.saved_at()?),
        "status": report.status,
    });
    if let Some(seconds) = report.recording_seconds {
        source["recording_seconds"] = json!(seconds);
    }
    Ok(source)
}

fn local_stamp(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Millis, false)
}
