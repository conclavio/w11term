use super::{GroupComparison, LiveCheck, Snapshot, check_exit_code};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{self, Path},
    process::ExitCode,
};
use w11term::{
    control,
    ssh::health::{
        group::{
            comparison::CheckReport,
            report::Report,
            watch::{DEFAULT_INTERVAL_SECONDS, Progress, Schedule},
        },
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
#[derive(Clone, Copy)]
pub(super) struct Options<'a> {
    schedule: Schedule,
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
        let schedule = Schedule::new(
            samples,
            interval_seconds.unwrap_or(DEFAULT_INTERVAL_SECONDS),
        )?;
        Ok(Self {
            schedule,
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
        let mut progress = Progress::new(self.schedule);
        for index in 1..=self.schedule.samples() {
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
            if progress.record(report.outcome) {
                break;
            }
            tokio::time::sleep(self.schedule.interval()).await;
        }
        let reason = if progress.outcome == Outcome::Exceeded {
            Reason::LimitExceeded
        } else {
            Reason::AllSamples
        };
        self.finish(progress.completed, progress.outcome, reason, None)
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
            samples_requested: self.schedule.samples(),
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
