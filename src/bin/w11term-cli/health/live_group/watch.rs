use super::{GroupCheckInputs, GroupComparison, GroupTarget, Snapshot, check_exit_code};
use anyhow::{Context, Result, ensure};
use chrono::Local;
use serde::Serialize;
use std::{
    fs,
    future::Future,
    io::{self, Write},
    num::NonZeroU64,
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    control,
    ssh::health::{
        group::{
            comparison::CheckReport,
            report::{Report, RolloutRoster},
            watch::{
                DEFAULT_INTERVAL_SECONDS, Progress, Schedule,
                evidence::{self, Evidence, RepeatPlan},
            },
        },
        saved::Outcome,
    },
    transcript,
};

#[path = "watch/fresh.rs"]
mod fresh;

pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --tab ID ",
    "(--retained-setup | --setup FILE | --baseline FILE [--policy PATH | LIMITS]) --samples COUNT ",
    "[--interval SECONDS] [--timeout SECONDS] [--output-directory NEW_DIRECTORY] [--evidence-file PATH]\n",
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --tab ID ",
    "--repeat-watch FILE [--baseline FILE] [--output-directory NEW_DIRECTORY] [--evidence-file PATH]\n",
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --repeat-watch FILE --open-group ",
    "[--baseline FILE] [--profile NAME ...] [--connect-timeout SECONDS] [--dry-run] ",
    "[--output-directory NEW_DIRECTORY] [--evidence-file PATH]\n",
    "Repeat a saved watch with its archived settings. For a version 1 archive, provide the original baseline report.\n",
    "Take 2 to 60 snapshots, waiting 5 seconds by default after each round. ",
    "Stop at the first breach.\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error. ",
    "With --evidence-file, Ctrl+C saves completed rounds and exits 130."
);
#[derive(Clone, Copy)]
pub(super) struct Options<'a> {
    schedule: Schedule,
    directory: Option<&'a Path>,
    evidence_file: Option<&'a Path>,
}

pub(super) struct Repeat<'a> {
    pub(super) inputs: GroupCheckInputs,
    pub(super) options: Options<'a>,
    pub(super) timeout_seconds: u64,
    roster: std::sync::Arc<RolloutRoster>,
}

pub(super) struct NewGroup<'a> {
    pub(super) pid: Option<u32>,
    pub(super) window_id: NonZeroU64,
    pub(super) profiles: Vec<String>,
    pub(super) dry_run: bool,
    pub(super) connect_timeout: u64,
    pub(super) repeat: Repeat<'a>,
}

impl<'a> Repeat<'a> {
    pub(super) fn load(
        archive: &Path,
        original_baseline: Option<&Path>,
        directory: Option<&'a Path>,
        evidence_file: Option<&'a Path>,
    ) -> Result<Self> {
        let evidence =
            Evidence::load(archive).context("Loading the archived SSH group Health watch")?;
        let baseline = super::super::watch_evidence::load_baseline(&evidence, original_baseline)?;
        let RepeatPlan {
            baseline,
            policy,
            schedule,
            timeout_seconds,
            roster,
        } = evidence.repeat_plan(baseline)?;
        Ok(Self {
            inputs: GroupCheckInputs::with_policy(baseline, policy, Some(roster.digest()?)),
            options: Options {
                schedule,
                directory,
                evidence_file,
            },
            timeout_seconds,
            roster,
        })
    }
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
        #[serde(skip_serializing_if = "Option::is_none")]
        evidence_path: Option<&'a Path>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    AllSamples,
    LimitExceeded,
    SnapshotFailed,
    Canceled,
}

#[derive(Debug)]
enum Stop {
    Settled,
    SnapshotFailed(String),
    Canceled,
}

struct Collection {
    progress: Progress,
    directory: Option<PathBuf>,
    evidence: Option<Capture>,
}

struct Capture {
    path: PathBuf,
    group: String,
    rounds: Vec<(GroupComparison, Outcome)>,
}

struct Destinations {
    directory: Option<PathBuf>,
    evidence: Option<PathBuf>,
}

impl<'a> Options<'a> {
    pub(super) fn new(
        samples: u64,
        interval_seconds: Option<u64>,
        directory: Option<&'a Path>,
        evidence_file: Option<&'a Path>,
    ) -> Result<Self> {
        let schedule = Schedule::new(
            samples,
            interval_seconds.unwrap_or(DEFAULT_INTERVAL_SECONDS),
        )?;
        Ok(Self {
            schedule,
            directory,
            evidence_file,
        })
    }

    pub(super) async fn run(
        self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        pid: Option<u32>,
    ) -> Result<ExitCode> {
        let destinations = self.prepare_destinations()?;
        let pid = control::resolve_pid(pid).await?;
        self.run_prepared(target, inputs, pid, destinations).await
    }

    fn prepare_destinations(self) -> Result<Destinations> {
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
        let evidence = self
            .evidence_file
            .map(|path| prepare_evidence_path(path, directory.as_deref(), self.schedule))
            .transpose()?;
        Ok(Destinations {
            directory,
            evidence,
        })
    }

    async fn run_prepared(
        self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        pid: u32,
        destinations: Destinations,
    ) -> Result<ExitCode> {
        let Destinations {
            directory,
            evidence,
        } = destinations;
        let evidence = evidence.map(|path| Capture {
            path,
            group: format!("SSH group tab {}", target.tab_id),
            rounds: Vec::new(),
        });
        if let Some(directory) = &directory {
            fs::create_dir(directory)
                .with_context(|| format!("Creating {}", directory.display()))?;
        }

        let observe_interrupt = evidence.is_some();
        let mut collection = Collection {
            progress: Progress::new(self.schedule),
            directory,
            evidence,
        };
        let collecting = self.collect(target, inputs, pid, &mut collection);
        let stop = if observe_interrupt {
            watch_until_interrupt(collecting, console_interrupt()).await?
        } else {
            collecting.await?
        };
        self.finish(target, inputs, collection, stop)
    }

    async fn collect(
        self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        pid: u32,
        collection: &mut Collection,
    ) -> Result<Stop> {
        let mut roster = inputs.pinned_roster.clone();
        for index in 1..=self.schedule.samples() {
            let wait_connected = if index == 1 {
                target.connect_timeout_seconds
            } else {
                None
            };
            let snapshot = target
                .snapshot(
                    Some(pid),
                    roster.clone(),
                    inputs.rollout_roster.as_deref(),
                    wait_connected,
                )
                .await
                .and_then(|snapshot| pin_roster(snapshot, &mut roster));
            let current = match snapshot {
                Ok(current) => current,
                Err(error) => {
                    return Ok(Stop::SnapshotFailed(format!("{error:#}")));
                }
            };
            let comparison = GroupComparison::new(&inputs.baseline, &current)?;
            let report = comparison.check(&inputs.limits)?;
            let path = collection
                .directory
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
            let outcome = report.outcome;
            if let Some(capture) = &mut collection.evidence {
                if capture.rounds.is_empty() {
                    current.group_name().clone_into(&mut capture.group);
                }
                capture.rounds.push((comparison, outcome));
            }
            if collection.progress.record(outcome) {
                break;
            }
            tokio::time::sleep(self.schedule.interval()).await;
        }
        Ok(Stop::Settled)
    }

    fn finish(
        self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        collection: Collection,
        stop: Stop,
    ) -> Result<ExitCode> {
        let canceled = matches!(stop, Stop::Canceled);
        let progress = &collection.progress;
        let (status, outcome, reason, error) = match &stop {
            Stop::Settled => (
                evidence::Status::Finished,
                progress.outcome,
                if progress.outcome == Outcome::Exceeded {
                    Reason::LimitExceeded
                } else {
                    Reason::AllSamples
                },
                None,
            ),
            Stop::SnapshotFailed(error) => (
                evidence::Status::Failed,
                Outcome::Inconclusive,
                Reason::SnapshotFailed,
                Some(error.as_str()),
            ),
            Stop::Canceled => (
                evidence::Status::Canceled,
                Outcome::Inconclusive,
                Reason::Canceled,
                None,
            ),
        };
        let evidence_path = if let Some(capture) = &collection.evidence {
            let plan = evidence::Plan {
                group: &capture.group,
                policy: &inputs.policy_name,
                baseline: &inputs.baseline,
                limits: inputs.limits,
                schedule: self.schedule,
                timeout_seconds: target.timeout_seconds,
                captured_at: Local::now().fixed_offset(),
            };
            let rounds: Vec<_> = capture
                .rounds
                .iter()
                .map(|(check, outcome)| (check, *outcome))
                .collect();
            transcript::save_with(&capture.path, false, |file| {
                evidence::write(plan, status, error, &rounds, file)
                    .map_err(|error| io::Error::other(format!("{error:#}")))
            })?;
            Some(capture.path.as_path())
        } else {
            None
        };
        emit(&Event::Finished {
            samples_completed: progress.completed,
            samples_requested: self.schedule.samples(),
            outcome,
            reason,
            error,
            evidence_path,
        })?;
        Ok(if canceled {
            ExitCode::from(130)
        } else {
            check_exit_code(outcome)
        })
    }
}

fn prepare_evidence_path(
    path: &Path,
    directory: Option<&Path>,
    schedule: Schedule,
) -> Result<PathBuf> {
    let path = path::absolute(path)?;
    let name = path
        .file_name()
        .context("Choose a file name for the Health watch evidence")?;
    let parent = path
        .parent()
        .context("Choose a directory for the Health watch evidence")?;
    if Some(parent) == directory {
        let name = name.to_string_lossy();
        let name = name.trim_end_matches([' ', '.']);
        ensure!(
            !(1..=schedule.samples())
                .any(|index| name.eq_ignore_ascii_case(&format!("sample-{index:02}.json"))),
            "The evidence file would collide with a per-round report"
        );
    } else {
        ensure!(
            parent.is_dir(),
            "Choose an existing directory for the Health watch evidence"
        );
    }
    ensure!(
        !path.try_exists()?,
        "The Health watch evidence destination already exists"
    );
    Ok(path)
}

async fn watch_until_interrupt(
    collecting: impl Future<Output = Result<Stop>>,
    canceled: impl Future<Output = io::Result<()>>,
) -> Result<Stop> {
    tokio::select! {
        biased;
        result = canceled => {
            result.context("Waiting for a console interrupt")?;
            Ok(Stop::Canceled)
        }
        result = collecting => result,
    }
}

async fn console_interrupt() -> io::Result<()> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    let mut ctrl_break = tokio::signal::windows::ctrl_break()?;
    let signal = tokio::select! {
        event = ctrl_c.recv() => event,
        event = ctrl_break.recv() => event,
    };
    signal.ok_or_else(|| io::Error::other("The console interrupt listener closed"))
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

fn emit(event: &impl Serialize) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, event)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn console_interrupt_settles_a_pending_watch_as_canceled() {
        let stop = watch_until_interrupt(std::future::pending(), async { Ok(()) })
            .await
            .unwrap();
        assert!(matches!(stop, Stop::Canceled));
    }
}
