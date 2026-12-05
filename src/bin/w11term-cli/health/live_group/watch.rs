use super::{GroupComparison, LiveCheck, Snapshot, check_exit_code};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{self, Path},
    process::ExitCode,
    time::Duration,
};
use w11term::{
    control,
    ssh::health::{
        group::{comparison::CheckReport, report::Report},
        saved::Outcome,
    },
    transcript,
};

pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --tab ID --baseline FILE ",
    "--samples COUNT [--interval SECONDS] [--timeout SECONDS] ",
    "[--policy PATH | LIMITS] [--output-directory NEW_DIRECTORY]\n",
    "Take 2 to 60 snapshots, waiting 5 seconds by default after each round. ",
    "Stop at the first breach.\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
const MAX_SAMPLES: u64 = 60;
const MAX_INTERVAL: u64 = 60;
const DEFAULT_INTERVAL: u64 = 5;

#[derive(Clone, Copy)]
pub(super) struct Options<'a> {
    samples: u64,
    interval: Duration,
    directory: Option<&'a Path>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event<'a> {
    Sample {
        index: u64,
        report: &'a CheckReport<'a>,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<&'a Path>,
    },
    Finished {
        samples_completed: u64,
        samples_requested: u64,
        outcome: Outcome,
        reason: Reason,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<&'a str>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    AllSamples,
    LimitExceeded,
    SnapshotFailed,
}

impl<'a> Options<'a> {
    pub(super) fn new(
        samples: u64,
        interval_seconds: Option<u64>,
        directory: Option<&'a Path>,
    ) -> Result<Self> {
        ensure!(
            (2..=MAX_SAMPLES).contains(&samples),
            "--samples must be from 2 to {MAX_SAMPLES}"
        );
        let interval = interval_seconds.unwrap_or(DEFAULT_INTERVAL);
        ensure!(
            (1..=MAX_INTERVAL).contains(&interval),
            "--interval must be from 1 to {MAX_INTERVAL} seconds"
        );
        Ok(Self {
            samples,
            interval: Duration::from_secs(interval),
            directory,
        })
    }

    pub(super) async fn run(self, check: &LiveCheck<'_>, baseline: &Report) -> Result<ExitCode> {
        let directory = self.directory.map(path::absolute).transpose()?;
        if let Some(directory) = &directory {
            ensure!(
                directory.file_name().is_some() && directory.parent().is_some_and(Path::is_dir),
                "Choose a new Health watch report directory inside an existing directory"
            );
            ensure!(
                !directory.try_exists()?,
                "The Health watch report directory already exists"
            );
        }
        let pid = control::resolve_pid(check.pid).await?;
        if let Some(directory) = &directory {
            fs::create_dir(directory)
                .with_context(|| format!("Creating {}", directory.display()))?;
        }

        let mut roster = None;
        let mut aggregate = Outcome::Passed;
        for index in 1..=self.samples {
            let snapshot = check
                .snapshot(Some(pid), roster.clone())
                .await
                .and_then(|snapshot| pin_roster(snapshot, &mut roster));
            let current = match snapshot {
                Ok(current) => current,
                Err(error) => {
                    return self.finish(
                        index - 1,
                        Outcome::Inconclusive,
                        Reason::SnapshotFailed,
                        Some(&format!("{error:#}")),
                    );
                }
            };
            let comparison = GroupComparison::new(baseline, &current)?;
            let report = comparison.check(&check.limits)?;
            let path = directory
                .as_ref()
                .map(|directory| directory.join(format!("sample-{index:02}.json")));
            if let Some(path) = &path {
                transcript::save_with(path, false, |file| report.write(file))?;
            }
            emit(&Event::Sample {
                index,
                report: &report,
                path: path.as_deref(),
            })?;
            if report.outcome == Outcome::Exceeded {
                return self.finish(index, Outcome::Exceeded, Reason::LimitExceeded, None);
            }
            if report.outcome == Outcome::Inconclusive {
                aggregate = Outcome::Inconclusive;
            }
            if index != self.samples {
                tokio::time::sleep(self.interval).await;
            }
        }
        self.finish(self.samples, aggregate, Reason::AllSamples, None)
    }

    fn finish(
        self,
        samples_completed: u64,
        outcome: Outcome,
        reason: Reason,
        error: Option<&str>,
    ) -> Result<ExitCode> {
        emit(&Event::Finished {
            samples_completed,
            samples_requested: self.samples,
            outcome,
            reason,
            error,
        })?;
        Ok(check_exit_code(outcome))
    }
}

fn pin_roster(snapshot: Snapshot, roster: &mut Option<String>) -> Result<Report> {
    let token = snapshot
        .roster_token
        .context("This w11term instance must be updated to watch its SSH group Health roster")?;
    ensure!(
        *roster.get_or_insert_with(|| token.clone()) == token,
        "The checked, shown SSH group roster changed"
    );
    Ok(snapshot.report)
}

fn emit(event: &Event<'_>) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, event)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}
