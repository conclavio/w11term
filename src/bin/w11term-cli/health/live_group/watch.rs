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
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N, --max-root-space-drop-mib N, --max-root-inode-drop N.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error. ",
    "With --evidence-file or --comparison-file, collection failures and Ctrl+C save completed rounds. ",
    "Ctrl+C exits 130 when the requested outputs are saved. ",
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
    CollectionFailed,
    PublicationFailed,
    Canceled,
}

#[derive(Debug)]
enum Stop {
    Settled,
    SnapshotFailed(String),
    CollectionFailed(String),
    Canceled,
}

impl Stop {
    fn from_collection(result: Result<Self>) -> Self {
        result.unwrap_or_else(|error| Self::CollectionFailed(format!("{error:#}")))
    }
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

impl Collection {
    fn record_round(
        &mut self,
        inputs: &GroupCheckInputs,
        index: u64,
        current: &Report,
        emit_event: &mut impl FnMut(&Event<'_>) -> Result<()>,
    ) -> Result<bool> {
        let comparison = GroupComparison::new(&inputs.baseline, current)
            .with_context(|| format!("Comparing Health watch round {index}"))?;
        let report = comparison
            .check(&inputs.limits)
            .with_context(|| format!("Checking Health watch round {index}"))?;
        let path = self
            .destinations
            .directory
            .as_ref()
            .map(|directory| directory.join(format!("sample-{index:02}.json")));
        if let Some(path) = &path {
            transcript::save_with(path, false, |file| report.write(file)).with_context(|| {
                format!("Saving Health watch round {index} to {}", path.display())
            })?;
        }
        emit_event(&Event::Sample {
            index,
            report: &report,
            path: path.as_deref(),
        })
        .with_context(|| format!("Writing Health watch round {index} to stdout"))?;
        // A round counts toward settlement only after its requested outputs succeed.
        let outcome = report.outcome;
        if let Some(capture) = &mut self.capture {
            if capture.rounds.is_empty() {
                current.group_name().clone_into(&mut capture.group);
            }
            capture.rounds.push((comparison, outcome));
        }
        Ok(self.progress.record(outcome))
    }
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
        let mut emit_event = |event: &Event<'_>| emit(event);
        let collecting = self.collect(target, inputs, pid, &mut collection, &mut emit_event);
        let result = if observe_interrupt {
            watch_until_interrupt(collecting, console_interrupt()).await
        } else {
            collecting.await
        };
        self.finish(
            target,
            inputs,
            collection,
            Stop::from_collection(result),
            &mut emit_event,
        )
    }

    async fn collect(
        &self,
        target: &GroupTarget,
        inputs: &GroupCheckInputs,
        pid: u32,
        collection: &mut Collection,
        emit_event: &mut impl FnMut(&Event<'_>) -> Result<()>,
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
            if collection.record_round(inputs, index, &current, emit_event)? {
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
        emit_event: &mut impl FnMut(&Event<'_>) -> Result<()>,
    ) -> Result<ExitCode> {
        let canceled = matches!(stop, Stop::Canceled);
        let progress = &collection.progress;
        let (status, outcome, mut reason, collection_error) = match &stop {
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
            Stop::CollectionFailed(error) => (
                evidence::Status::Failed,
                Outcome::Inconclusive,
                Reason::CollectionFailed,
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
        let mut evidence_path = None;
        let mut comparison_path = None;
        let mut publication_errors = Vec::new();
        if let Some(capture) = &collection.capture {
            let captured_at = Local::now().fixed_offset();
            let plan = || evidence::Plan {
                group: &capture.group,
                policy: &inputs.policy_name,
                baseline: &inputs.baseline,
                limits: inputs.limits,
                schedule: self.schedule,
                timeout_seconds: target.timeout_seconds,
                captured_at,
            };
            let rounds: Vec<_> = capture
                .rounds
                .iter()
                .map(|(check, outcome)| (check, *outcome))
                .collect();
            if let Some(path) = evidence {
                match transcript::save_with(path, false, |file| {
                    evidence::write(plan(), status, collection_error, &rounds, file)
                        .map_err(|error| io::Error::other(format!("{error:#}")))
                }) {
                    Ok(()) => evidence_path = Some(path.as_path()),
                    Err(error) => {
                        publication_errors.push(format!("Saving Health watch evidence: {error:#}"))
                    }
                }
            }
            if let Some(output) = comparison {
                let label = evidence.as_deref().and_then(Path::file_name).map_or_else(
                    || "Repeated watch".into(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let published = (|| {
                    let repeat =
                        WatchDocument::capture(label, plan(), status, collection_error, &rounds)?;
                    let archive = WatchComparison::from_documents_with_policy(
                        [Arc::clone(&output.original), Arc::new(repeat)],
                        output.shared_policy.clone(),
                    )?;
                    transcript::save_with(&output.path, false, |file| {
                        archive
                            .write_archive(file)
                            .map_err(|error| io::Error::other(format!("{error:#}")))
                    })
                })();
                match published {
                    Ok(()) => comparison_path = Some(output.path.as_path()),
                    Err(error) => publication_errors
                        .push(format!("Saving Health watch comparison: {error:#}")),
                }
            }
        }
        let publication_failed = !publication_errors.is_empty();
        let error = if publication_failed {
            if let Some(error) = collection_error {
                publication_errors.insert(0, error.to_owned());
            } else {
                reason = Reason::PublicationFailed;
            }
            Some(publication_errors.join("\n"))
        } else {
            collection_error.map(str::to_owned)
        };
        let result = emit_event(&Event::Finished {
            samples_completed: progress.completed,
            samples_requested: self.schedule.samples(),
            outcome,
            reason,
            error: error.as_deref(),
            evidence_path,
            comparison_path,
        })
        .context("Writing the Health watch result to stdout");
        if let Some(error) = error {
            result.context(error)?;
        } else {
            result?;
        }
        Ok(if publication_failed {
            ExitCode::FAILURE
        } else if canceled {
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
    emit_to(&mut io::stdout().lock(), event)
}

fn emit_to(output: &mut impl Write, event: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *output, event)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::group::{
        Reading,
        report::{Host, Sort},
    };

    fn watch_inputs() -> (GroupTarget, GroupCheckInputs) {
        let timestamp = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:30:00-07:00").unwrap();
        let reading = Reading {
            cpu_percent: Some(20),
            memory_used: 25,
            memory_total: 100,
            load_one_minute: 0.25,
            root_space: None,
            root_inodes: None,
            uptime_seconds: 1,
            sampled_at: timestamp,
        };
        let baseline = Report::new(
            "Fleet",
            timestamp,
            timestamp,
            Sort::Roster,
            vec![Host::new(1, "East", None, "ops@east:22", Ok(&reading))],
        );
        let target = GroupTarget {
            pid: None,
            window_id: NonZeroU64::MIN,
            tab_id: NonZeroU64::MIN,
            timeout_seconds: 30,
            connect_timeout_seconds: None,
        };
        let inputs = GroupCheckInputs {
            baseline: Arc::new(baseline),
            limits: w11term::ssh::health::group::comparison::Limits {
                memory_used_increase_bytes: Some(1),
                ..Default::default()
            },
            policy_name: "Memory limit".into(),
            rollout_roster: None,
            pinned_roster: None,
        };
        (target, inputs)
    }

    fn start_collection(options: &Options<'_>) -> Collection {
        let destinations = options.prepare_destinations().unwrap();
        if let Some(directory) = &destinations.directory {
            fs::create_dir(directory).unwrap();
        }
        Collection {
            progress: Progress::new(options.schedule),
            destinations,
            capture: Some(Capture {
                group: "Fleet".into(),
                rounds: Vec::new(),
            }),
        }
    }

    struct BrokenStdout {
        fail_on_flush: bool,
        message: &'static str,
    }

    impl Write for BrokenStdout {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail_on_flush {
                Ok(bytes.len())
            } else {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, self.message))
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, self.message))
        }
    }

    #[test]
    fn broken_sample_and_final_stdout_preserve_committed_watch_evidence() {
        for fail_on_flush in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let samples = root.path().join("samples");
            let saved = root.path().join("watch.json");
            let options = Options::new(2, Some(1), Some(&samples), Some(&saved)).unwrap();
            let (target, inputs) = watch_inputs();
            let mut collection = start_collection(&options);
            let mut stdout = Vec::new();
            let first = collection.record_round(&inputs, 1, &inputs.baseline, &mut |event| {
                emit_to(&mut stdout, event)
            });
            assert!(!first.unwrap());
            let mut sample_stdout = BrokenStdout {
                fail_on_flush,
                message: "sample stdout closed",
            };
            let second = collection.record_round(&inputs, 2, &inputs.baseline, &mut |event| {
                emit_to(&mut sample_stdout, event)
            });
            let stop = Stop::from_collection(second.map(|_| Stop::Settled));
            let mut final_stdout = BrokenStdout {
                fail_on_flush,
                message: "final stdout closed",
            };
            let result = options.finish(&target, &inputs, collection, stop, &mut |event| {
                emit_to(&mut final_stdout, event)
            });
            let error = format!("{:#}", result.unwrap_err());
            assert!(error.contains("Writing Health watch round 2 to stdout"));
            assert!(error.contains("sample stdout closed"));
            assert!(error.contains("final stdout closed"));

            let evidence = evidence::Evidence::load(&saved).unwrap();
            assert_eq!(evidence.summary.status, evidence::Status::Failed);
            assert_eq!(evidence.rounds.len(), 1);
            let saved_error = evidence.summary.error.unwrap();
            assert!(saved_error.contains("sample stdout closed"));
            assert!(!saved_error.contains("final stdout closed"));
            assert!(samples.join("sample-01.json").is_file());
            assert!(samples.join("sample-02.json").is_file());
        }
    }

    #[test]
    fn a_watch_archive_collision_does_not_prevent_the_other_archive() {
        for block_evidence in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let saved = root.path().join("watch.json");
            let comparison_path = root.path().join("comparison.json");
            let mut options = Options::new(2, Some(1), None, Some(&saved)).unwrap();
            let (target, inputs) = watch_inputs();
            let original = WatchDocument::capture(
                "original watch".into(),
                evidence::Plan {
                    group: "Fleet",
                    policy: &inputs.policy_name,
                    baseline: &inputs.baseline,
                    limits: inputs.limits,
                    schedule: options.schedule,
                    timeout_seconds: target.timeout_seconds,
                    captured_at: Local::now().fixed_offset(),
                },
                evidence::Status::Canceled,
                None,
                &[],
            )
            .unwrap();
            options.comparison = Some(ComparisonOutput {
                path: &comparison_path,
                original: Arc::new(original),
                shared_policy: None,
            });
            let mut collection = start_collection(&options);
            assert!(
                !collection
                    .record_round(&inputs, 1, &inputs.baseline, &mut |_| Ok(()))
                    .unwrap()
            );
            assert!(
                collection
                    .record_round(&inputs, 2, &inputs.baseline, &mut |_| Ok(()))
                    .unwrap()
            );
            let blocked = if block_evidence {
                &saved
            } else {
                &comparison_path
            };
            fs::write(blocked, "unrelated existing file").unwrap();
            let mut stdout = Vec::new();
            let exit = options
                .finish(&target, &inputs, collection, Stop::Settled, &mut |event| {
                    emit_to(&mut stdout, event)
                })
                .unwrap();
            assert_eq!(exit, ExitCode::FAILURE);
            assert_eq!(
                fs::read_to_string(blocked).unwrap(),
                "unrelated existing file"
            );
            let finished: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
            assert_eq!(finished["type"], "finished");
            assert_eq!(finished["samples_completed"], 2);
            assert_eq!(finished["reason"], "publication_failed");
            let publication_error = finished["error"].as_str().unwrap();
            if block_evidence {
                assert!(publication_error.contains("Saving Health watch evidence"));
                assert!(finished.get("evidence_path").is_none());
                assert_eq!(
                    finished["comparison_path"],
                    serde_json::json!(comparison_path)
                );
                let (after, _) =
                    WatchComparison::read_archive_document(&comparison_path, ArchiveSide::After)
                        .unwrap();
                assert_eq!(after.evidence().summary.status, evidence::Status::Finished);
                assert_eq!(after.evidence().rounds.len(), 2);
            } else {
                assert!(publication_error.contains("Saving Health watch comparison"));
                assert!(finished.get("comparison_path").is_none());
                assert_eq!(finished["evidence_path"], serde_json::json!(saved));
                let evidence = evidence::Evidence::load(&saved).unwrap();
                assert_eq!(evidence.summary.status, evidence::Status::Finished);
                assert_eq!(evidence.rounds.len(), 2);
            }
        }
    }

    #[tokio::test]
    async fn console_interrupt_settles_a_pending_watch_as_canceled() {
        let stop = watch_until_interrupt(std::future::pending(), async { Ok(()) })
            .await
            .unwrap();
        assert!(matches!(stop, Stop::Canceled));
    }
}
