use super::{GroupCheckInputs, GroupComparison, GroupTarget, Snapshot, check_exit_code};
use anyhow::{Context, Result, ensure};
use chrono::Local;
use serde::Serialize;
use std::{
    ffi::OsStr,
    fs,
    future::Future,
    io::{self, Write},
    num::NonZeroU64,
    os::windows::ffi::OsStrExt,
    path::{self, Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use w11term::{
    control,
    ssh::health::{
        group::{
            comparison::CheckReport,
            report::{Report, RolloutRoster},
            rollout_setup::NamedPolicy,
            watch::{
                DEFAULT_INTERVAL_SECONDS, Progress, Schedule,
                evidence::{
                    self, RepeatPlan, WatchDocument,
                    comparison::{ArchiveSide, Comparison as WatchComparison},
                },
            },
        },
        saved::Outcome,
    },
    transcript,
};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

#[path = "watch/fresh.rs"]
mod fresh;

pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --tab ID ",
    "(--retained-setup | --setup FILE | --baseline FILE [--policy PATH | LIMITS]) --samples COUNT ",
    "[--interval SECONDS] [--timeout SECONDS] [--output-directory NEW_DIRECTORY] [--evidence-file PATH]\n",
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --tab ID ",
    "--repeat-watch FILE [--side before|after] [--baseline FILE] [--repeat-policy PATH | --use-shared-policy] ",
    "[--output-directory NEW_DIRECTORY] [--evidence-file PATH] [--comparison-file PATH]\n",
    "w11term-cli [--pid PID] watch-live-ssh-group-health --window ID --repeat-watch FILE --open-group ",
    "[--side before|after] [--baseline FILE] [--repeat-policy PATH | --use-shared-policy] ",
    "[--profile NAME ...] [--connect-timeout SECONDS] [--dry-run] ",
    "[--output-directory NEW_DIRECTORY] [--evidence-file PATH] [--comparison-file PATH]\n",
    "Repeat a saved watch with its recorded settings. Use --side to select a watch in a comparison archive. ",
    "Use --repeat-policy to load new limits or --use-shared-policy to use the comparison's saved shared policy. ",
    "If the watch stores only a baseline digest, provide the original report with --baseline.\n",
    "Take 2 to 60 snapshots, waiting 5 seconds by default after each round. ",
    "Stop at the first breach.\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error. ",
    "With --evidence-file or --comparison-file, Ctrl+C saves completed rounds and exits 130. ",
    "--comparison-file saves the original and repeat in a portable comparison archive."
);
pub(super) struct Options<'a> {
    schedule: Schedule,
    directory: Option<&'a Path>,
    evidence_file: Option<&'a Path>,
    comparison: Option<ComparisonOutput<&'a Path>>,
}

struct ComparisonOutput<P> {
    path: P,
    original: Arc<WatchDocument>,
    shared_policy: Option<NamedPolicy>,
}

pub(super) struct RepeatSource<'a> {
    pub(super) path: &'a Path,
    pub(super) side: Option<ArchiveSide>,
    pub(super) policy_file: Option<&'a Path>,
    pub(super) use_shared_policy: bool,
}

pub(super) struct Repeat<'a> {
    pub(super) inputs: GroupCheckInputs,
    pub(super) options: Options<'a>,
    pub(super) timeout_seconds: u64,
    roster: Arc<RolloutRoster>,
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
        source: RepeatSource<'_>,
        original_baseline: Option<&Path>,
        directory: Option<&'a Path>,
        evidence_file: Option<&'a Path>,
        comparison_file: Option<&'a Path>,
    ) -> Result<Self> {
        let (original, embedded_policy) = if let Some(side) = source.side {
            WatchComparison::read_archive_document(source.path, side)
                .context("Loading the SSH group Health watch comparison archive")?
        } else {
            (
                WatchDocument::load(source.path).context(
                    "Loading the archived SSH group Health watch. For a comparison archive, choose --side before or after",
                )?,
                None,
            )
        };
        let evidence = original.evidence();
        let baseline = super::super::watch_evidence::load_baseline(evidence, original_baseline)?;
        let shared_policy = if source.use_shared_policy {
            Some(embedded_policy.context("This comparison archive has no saved shared policy")?)
        } else {
            None
        };
        let override_policy = if let Some(path) = source.policy_file {
            Some(NamedPolicy::load(path).context("Loading the revised Health watch policy")?)
        } else {
            shared_policy.clone()
        };
        let plan = match override_policy {
            Some(policy) => evidence.repeat_plan_with_policy(baseline, policy)?,
            None => evidence.repeat_plan(baseline)?,
        };
        let RepeatPlan {
            baseline,
            policy,
            schedule,
            timeout_seconds,
            roster,
        } = plan;
        Ok(Self {
            inputs: GroupCheckInputs::with_policy(baseline, policy, Some(roster.digest()?)),
            options: Options {
                schedule,
                directory,
                evidence_file,
                comparison: comparison_file.map(|path| ComparisonOutput {
                    path,
                    original: Arc::new(original),
                    shared_policy,
                }),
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
        #[serde(skip_serializing_if = "Option::is_none")]
        comparison_path: Option<&'a Path>,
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
    destinations: Destinations,
    capture: Option<Capture>,
}

struct Capture {
    group: String,
    rounds: Vec<(GroupComparison, Outcome)>,
}

struct Destinations {
    directory: Option<PathBuf>,
    evidence: Option<PathBuf>,
    comparison: Option<ComparisonOutput<PathBuf>>,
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
            comparison: None,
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

    fn prepare_destinations(&self) -> Result<Destinations> {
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
        let directory_key = directory.as_deref().map(destination_key).transpose()?;
        let evidence = self
            .evidence_file
            .map(|path| {
                prepare_watch_path(path, "evidence", directory_key.as_deref(), self.schedule)
            })
            .transpose()?;
        let comparison = self
            .comparison
            .as_ref()
            .map(|output| -> Result<_> {
                Ok(ComparisonOutput {
                    path: prepare_watch_path(
                        output.path,
                        "comparison",
                        directory_key.as_deref(),
                        self.schedule,
                    )?,
                    original: Arc::clone(&output.original),
                    shared_policy: output.shared_policy.clone(),
                })
            })
            .transpose()?;
        if let (Some(evidence), Some(comparison)) = (&evidence, &comparison) {
            ensure!(
                !same_windows_name(
                    destination_key(evidence)?.as_os_str(),
                    destination_key(&comparison.path)?.as_os_str()
                ),
                "The Health watch evidence and comparison need separate destinations"
            );
        }
        Ok(Destinations {
            directory,
            evidence,
            comparison,
        })
    }

    async fn run_prepared(
        self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        pid: u32,
        destinations: Destinations,
    ) -> Result<ExitCode> {
        let capture =
            (destinations.evidence.is_some() || destinations.comparison.is_some()).then(|| {
                Capture {
                    group: format!("SSH group tab {}", target.tab_id),
                    rounds: Vec::new(),
                }
            });
        if let Some(directory) = &destinations.directory {
            fs::create_dir(directory)
                .with_context(|| format!("Creating {}", directory.display()))?;
        }

        let observe_interrupt = capture.is_some();
        let mut collection = Collection {
            progress: Progress::new(self.schedule),
            destinations,
            capture,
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
        &self,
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
                .destinations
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
            if let Some(capture) = &mut collection.capture {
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
        &self,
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
        let Destinations {
            evidence,
            comparison,
            ..
        } = &collection.destinations;
        if let Some(capture) = &collection.capture {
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
            if let Some(output) = comparison {
                let label = evidence.as_deref().and_then(Path::file_name).map_or_else(
                    || "Repeated watch".into(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let repeat = Arc::new(WatchDocument::capture(label, plan, status, error, &rounds)?);
                let archive = WatchComparison::from_documents_with_policy(
                    [Arc::clone(&output.original), Arc::clone(&repeat)],
                    output.shared_policy.clone(),
                )?;
                if let Some(evidence) = evidence {
                    transcript::save_with(evidence, false, |file| repeat.write_json(file))?;
                }
                transcript::save_with(&output.path, false, |file| {
                    archive
                        .write_archive(file)
                        .map_err(|error| io::Error::other(format!("{error:#}")))
                })?;
            } else if let Some(path) = evidence {
                transcript::save_with(path, false, |file| {
                    evidence::write(plan, status, error, &rounds, file)
                        .map_err(|error| io::Error::other(format!("{error:#}")))
                })?;
            }
        }
        emit(&Event::Finished {
            samples_completed: progress.completed,
            samples_requested: self.schedule.samples(),
            outcome,
            reason,
            error,
            evidence_path: evidence.as_deref(),
            comparison_path: comparison.as_ref().map(|output| output.path.as_path()),
        })?;
        Ok(if canceled {
            ExitCode::from(130)
        } else {
            check_exit_code(outcome)
        })
    }
}

fn prepare_watch_path(
    path: &Path,
    kind: &str,
    directory_key: Option<&Path>,
    schedule: Schedule,
) -> Result<PathBuf> {
    let path = path::absolute(path)?;
    let name = path
        .file_name()
        .with_context(|| format!("Choose a file name for the Health watch {kind}"))?;
    let parent = path
        .parent()
        .with_context(|| format!("Choose a directory for the Health watch {kind}"))?;
    let in_report_directory = directory_key.is_some_and(|directory| {
        destination_key(parent)
            .is_ok_and(|key| same_windows_name(key.as_os_str(), directory.as_os_str()))
    });
    if in_report_directory {
        ensure!(
            !(1..=schedule.samples()).any(|index| same_windows_name(
                name,
                OsStr::new(&format!("sample-{index:02}.json"))
            )),
            "The Health watch {kind} file would collide with a per-round report"
        );
    } else {
        ensure!(
            parent.is_dir(),
            "Choose an existing directory for the Health watch {kind}"
        );
    }
    if let Some(directory) = directory_key {
        ensure!(
            !same_windows_name(destination_key(&path)?.as_os_str(), directory.as_os_str()),
            "The Health watch {kind} file would replace the per-round report directory"
        );
    }
    ensure!(
        !path.try_exists()?,
        "The Health watch {kind} destination already exists"
    );
    Ok(path)
}

fn destination_key(path: &Path) -> io::Result<PathBuf> {
    let an_output_path = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an output file or directory name",
        )
    };
    let parent = path.parent().ok_or_else(an_output_path)?;
    let name = path.file_name().ok_or_else(an_output_path)?;
    let resolved = match fs::canonicalize(parent) {
        Ok(parent) => parent,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // The per-round report directory may be created after preflight.
            let directory = parent.file_name().ok_or_else(an_output_path)?;
            let existing = parent.parent().ok_or_else(an_output_path)?;
            fs::canonicalize(existing)?.join(directory)
        }
        Err(error) => return Err(error),
    };
    Ok(resolved.join(name))
}

fn same_windows_name(left: &OsStr, right: &OsStr) -> bool {
    let normalized = |name: &OsStr| {
        let mut units: Vec<_> = name.encode_wide().collect();
        while matches!(units.last(), Some(0x20 | 0x2e)) {
            units.pop();
        }
        units
    };
    let left = normalized(left);
    let right = normalized(right);
    unsafe { CompareStringOrdinal(&left, &right, true) == CSTR_EQUAL }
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
