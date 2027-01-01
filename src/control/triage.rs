use super::*;
use crate::sftp::TransferCancel;
use crate::ssh::{
    CaptureStop, TriageReport, TriageTarget,
    health::{
        ContainerId, DockerActivityFilter, InvocationId, JournalBootId, JournalSeverity, LogRange,
        OomIncrease, ProcessScope, ServiceRunList, ServiceUnit, SystemdTimer,
        Target as HealthTarget, TimerUnit,
        group::{
            SnapshotPlan,
            report::Report as GroupHealthReport,
            rollout_setup::NamedPolicy,
            watch::{
                evidence::{
                    WatchDocument,
                    comparison::{ArchiveSide, Comparison as WatchComparison},
                },
                validate_connection_wait,
            },
        },
        log_snapshot::{
            capture as health_log,
            comparison::{CaptureRequest, CaptureSource, save_journal_archive, save_live_archive},
        },
        saved::docker_usage::{
            Budget as DockerBudget, DockerPeakEvidencePlan, DockerPeakEvidenceSample,
            Recording as DockerUsageRecording, RecordingComparisonOptions,
            Scope as DockerUsageScope, Sort as DockerUsageSort, validate_recording_budgets,
        },
        saved::history::{
            SavedHistory, SavedOomIncrease,
            oom::{latest_increase, select_increase},
            oom_bundle,
        },
        spike::{Rule as HealthRule, Selectors, Streak},
        validate_record_duration,
    },
    triage::{cpu_profile::Recording, diagnostic_destination},
};
use chrono::{DateTime, Local, SecondsFormat, TimeDelta, Utc};
use std::{
    fs::File,
    io::Write,
    num::{NonZeroU32, NonZeroU64},
};

mod fleet;
pub use fleet::LinuxTriageBatchReceipt;

pub(super) struct CapturePaths {
    pub capture: PathBuf,
    pub report: Option<PathBuf>,
}

use super::CancelTransferOnDrop as CancelDiagnosticArchive;

pub struct RetainedGroupRollout {
    pub baseline: Arc<GroupHealthReport>,
    pub policy: NamedPolicy,
    pub roster_token: String,
}

pub(super) struct GroupHealthScope<'a> {
    pub expected_roster: Option<&'a str>,
    pub expected_rollout_roster: Option<&'a str>,
    pub wait_connected_seconds: Option<u64>,
}

impl GroupHealthScope<'_> {
    fn check(&self, plan: &SnapshotPlan, roster_token: &str) -> Result<()> {
        ensure!(
            self.expected_roster
                .is_none_or(|expected| expected == roster_token),
            "The checked, shown SSH group roster changed"
        );
        if let Some(expected) = self.expected_rollout_roster {
            ensure!(
                plan.rollout_roster_digest()? == expected,
                "The recorded rollout roster and the checked, shown hosts must have the same SSH addresses"
            );
        }
        Ok(())
    }
}

impl std::fmt::Debug for RetainedGroupRollout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetainedGroupRollout")
            .finish_non_exhaustive()
    }
}

pub(super) struct ServiceRunSelection<'a> {
    pub pane: u64,
    pub generation: Option<NonZeroU64>,
    pub unit: &'a str,
    pub invocation: &'a str,
    pub range: Option<health_log::Bounds>,
}

fn timer_endpoint(target: &HealthTarget) -> String {
    let (host, user, port) = target.endpoint();
    crate::diagnostic_text::ssh_endpoint(user, host, port)
}

fn timer_time(instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Micros, false)
}

fn timer_value(timer: &SystemdTimer, state: Option<&str>) -> Value {
    json!({
        "unit": timer.name,
        "listed_in_schedule": timer.listed_by_manager,
        "inspectable": timer.can_inspect(),
        "unit_file_state": state,
        "next": timer.next.map(timer_time),
        "last": timer.last.map(timer_time),
        "activates": timer.activates.iter().map(|unit| unit.name.as_str()).collect::<Vec<_>>(),
    })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitForSshHealth {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub metric: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_basis_points: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_bytes_per_second: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_micros: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_thousandths: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consecutive: Option<u16>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub processes: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub process_io: bool,
    #[serde(default = "super::default_wait_timeout")]
    pub timeout_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_file: Option<PathBuf>,
}

impl WaitForSshHealth {
    fn prepare(&self) -> Result<(HealthRule, Streak)> {
        use crate::ssh::health::{
            DiskUnit, HISTORY_INTERVAL, NamedBlockDevice, PressureSeries, RemotePath,
            memory_activity::Metric as MemoryMetric,
            spike::{Limit, Metric},
        };
        ensure!(self.pane != 0, "Provide a positive pane ID");
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "Health wait timeout must be 1..=3600 seconds"
        );
        ensure!(
            !(self.processes || self.process_io) || self.output_file.is_some(),
            "Include --output-file to save process details with a health match"
        );
        let metric = match self.metric.as_str() {
            "cpu" => Metric::Cpu,
            "core" => Metric::Core,
            "disk-busy" if self.device.is_some() => Metric::DeviceBusy(None),
            "disk-busy" => Metric::AnyDeviceBusy,
            "disk-read-wait" => Metric::DeviceReadWait(None),
            "disk-write-wait" => Metric::DeviceWriteWait(None),
            "ram" => Metric::Ram,
            "ram-available" => Metric::RamAvailable,
            "swap" => Metric::Swap,
            "swap-in" => Metric::MemoryActivity(MemoryMetric::SwapIn),
            "swap-out" => Metric::MemoryActivity(MemoryMetric::SwapOut),
            "major-page-faults" => Metric::MemoryActivity(MemoryMetric::MajorFaults),
            "root" => Metric::Root,
            "root-inodes" => Metric::RootInodes,
            "mount" | "mount-free" => Metric::Mount(DiskUnit::Space, None),
            "mount-inodes" | "mount-free-inodes" => Metric::Mount(DiskUnit::Inodes, None),
            "oom" => Metric::Oom,
            "packet-problems" => Metric::PacketProblems(None),
            "network-rx" => Metric::NetworkRx(None),
            "network-tx" => Metric::NetworkTx(None),
            "cpu-some" => Metric::Pressure(PressureSeries::CpuSome),
            "memory-some" => Metric::Pressure(PressureSeries::MemorySome),
            "memory-full" => Metric::Pressure(PressureSeries::MemoryFull),
            "io-some" => Metric::Pressure(PressureSeries::IoSome),
            "io-full" => Metric::Pressure(PressureSeries::IoFull),
            _ => anyhow::bail!("Unknown SSH Health metric"),
        };
        let disk_wait = matches!(
            metric,
            Metric::DeviceReadWait(_) | Metric::DeviceWriteWait(_)
        );
        ensure!(
            !disk_wait || self.device.is_some(),
            "Provide --device with the exact Linux block device name"
        );
        if let Some(name) = self.device.as_deref() {
            ensure!(
                disk_wait || matches!(metric, Metric::DeviceBusy(_)),
                "--device requires --metric disk-busy, disk-read-wait or disk-write-wait"
            );
            ensure!(
                NamedBlockDevice::valid_name(name),
                "Invalid --device name. Use the Linux block device name, such as vda or nvme0n1"
            );
        }
        if matches!(metric, Metric::Mount(..)) {
            let path = self
                .mount
                .as_deref()
                .context("Provide --mount with the exact Linux mount path")?;
            RemotePath::from_utf8(path).context("Invalid --mount path")?;
        } else {
            ensure!(self.mount.is_none(), "--mount requires a mount metric");
        }
        let throughput = matches!(metric, Metric::NetworkRx(_) | Metric::NetworkTx(_));
        if throughput || matches!(metric, Metric::PacketProblems(_)) {
            let name = self
                .interface
                .as_deref()
                .context("Provide --interface with the exact Linux interface name")?;
            // Match /proc/net/dev literally. Neither "any" nor a number is a
            // capture selector here, and the name never enters a shell command.
            ensure!(
                (1..=15).contains(&name.len())
                    && !matches!(name, "." | "..")
                    && !name.contains(['/', ':'])
                    && !name.chars().any(|c| c.is_control() || c.is_whitespace()),
                "Invalid --interface name. Use a Linux device name of 1 to 15 bytes"
            );
        } else {
            ensure!(
                self.interface.is_none(),
                "--interface requires --metric network-rx, network-tx or packet-problems"
            );
        }
        ensure!(
            throughput || self.limit_bytes_per_second.is_none(),
            "limit_bytes_per_second requires --metric network-rx or network-tx"
        );
        ensure!(
            disk_wait || self.limit_micros.is_none(),
            "limit_micros requires --metric disk-read-wait or disk-write-wait"
        );
        let activity = matches!(metric, Metric::MemoryActivity(_));
        ensure!(
            activity || self.limit_thousandths.is_none(),
            "limit_thousandths requires --metric swap-in, swap-out or major-page-faults"
        );
        let limit = if activity {
            ensure!(
                self.limit_basis_points.is_none() && self.at_most.is_none(),
                "Use only --at-least in pages or faults per second for memory activity"
            );
            Limit::Activity(
                self.limit_thousandths
                    .filter(|rate| *rate > 0)
                    .context("Provide --at-least as a positive memory activity rate")?,
            )
        } else if disk_wait {
            ensure!(
                self.limit_basis_points.is_none() && self.at_most.is_none(),
                "Use only --at-least in milliseconds for disk wait"
            );
            Limit::Micros(
                self.limit_micros
                    .filter(|micros| *micros > 0)
                    .context("Provide --at-least in positive milliseconds for disk wait")?,
            )
        } else if throughput {
            ensure!(
                self.limit_basis_points.is_none() && self.at_most.is_none(),
                "Use only --at-least in bytes per second for network throughput"
            );
            Limit::BytesPerSecond(
                self.limit_bytes_per_second
                    .filter(|rate| *rate > 0)
                    .context(
                        "Provide --at-least for network throughput in positive bytes per second",
                    )?,
            )
        } else if matches!(
            self.metric.as_str(),
            "ram-available" | "mount-free" | "mount-free-inodes"
        ) {
            ensure!(
                self.limit_basis_points.is_none(),
                "Use only --at-most for --metric {}",
                self.metric
            );
            Limit::AtMost(
                self.at_most
                    .with_context(|| format!("Provide --at-most for --metric {}", self.metric))?,
            )
        } else if matches!(metric, Metric::Oom | Metric::PacketProblems(_)) {
            ensure!(
                self.limit_basis_points.is_none() && self.at_most.is_none(),
                "Omit --at-least and --at-most for --metric {}",
                self.metric
            );
            ensure!(
                self.consecutive.is_none_or(|count| count == 1),
                "Omit --consecutive for --metric {}",
                self.metric
            );
            Limit::BasisPoints(0)
        } else {
            ensure!(
                self.at_most.is_none(),
                "--at-most requires --metric ram-available, mount-free or mount-free-inodes"
            );
            Limit::BasisPoints(match (metric, self.limit_basis_points) {
                (Metric::Pressure(_), Some(n @ 1..=10000)) => n,
                (Metric::Pressure(_), _) => {
                    anyhow::bail!("Provide --at-least from 0.01 to 100 percent for pressure")
                }
                (_, Some(n @ 100..=10000)) if n % 100 == 0 => n,
                _ => anyhow::bail!("Provide --at-least as a whole percent from 1 through 100"),
            })
        };
        let streak = Streak::new(self.consecutive.unwrap_or(1))?;
        if streak.required() > 1 {
            // Interval measurements need a baseline. Gauges can match immediately.
            let needs_baseline = throughput
                || activity
                || disk_wait
                || matches!(
                    metric,
                    Metric::Cpu | Metric::Core | Metric::AnyDeviceBusy | Metric::DeviceBusy(_)
                );
            let intervals = u64::from(streak.required() - 1) + u64::from(needs_baseline);
            let minimum = intervals * HISTORY_INTERVAL.as_secs();
            ensure!(
                self.timeout_seconds > minimum,
                "Use --timeout greater than {minimum} seconds for this many consecutive readings"
            );
        }
        Ok((HealthRule { metric, limit }, streak))
    }

    pub fn validate(&self) -> Result<()> {
        self.prepare().map(drop)
    }
}

async fn save_health_snapshot(
    path: PathBuf,
    report: crate::ssh::health::Report,
) -> Result<PathBuf> {
    tokio::task::spawn_blocking(move || {
        crate::transcript::save_with(&path, false, |file| report.write(file))?;
        Ok(path)
    })
    .await?
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitForDockerEvent {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    #[serde(default)]
    pub filter: String,
    #[serde(default = "super::default_wait_timeout")]
    pub timeout_seconds: u64,
}

impl WaitForDockerEvent {
    fn prepare(&self) -> Result<DockerActivityFilter> {
        ensure!(self.pane != 0, "Provide a positive pane ID");
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "Docker event wait timeout must be 1..=3600 seconds"
        );
        DockerActivityFilter::checked(&self.filter)
    }

    pub fn validate(&self) -> Result<()> {
        self.prepare().map(drop)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitForSshLog {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub source: health_log::Source,
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_word: bool,
    #[serde(default)]
    pub original_timestamps: bool,
    #[serde(default = "super::default_wait_timeout")]
    pub timeout_seconds: u64,
}

impl WaitForSshLog {
    fn prepare(&self) -> Result<((String, bool), regex::Regex)> {
        ensure!(self.pane != 0, "Provide a positive pane ID");
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "Log wait timeout must be 1..=3600 seconds"
        );
        let query = crate::ssh::health::log_snapshot::text::Query {
            text: self.pattern.clone(),
            regex: self.regex,
            match_case: self.match_case,
            whole_word: self.whole_word,
        };
        Ok((
            self.source.new_entries_command()?,
            query.compile().context("Invalid log search")?,
        ))
    }

    pub fn validate(&self) -> Result<()> {
        self.prepare().map(drop)
    }
}

async fn save_ssh_health_log(
    pane: u64,
    target: HealthTarget,
    options: health_log::Options,
    output_file: PathBuf,
) -> Result<Value> {
    let generation = target.connection_generation();
    let (_cancel, cancel) = oneshot::channel();
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let mut snapshot = health_log::Snapshot::collect(target, options, cancel)?;
        crate::transcript::save_with(&output_file, false, |file| {
            snapshot.write(std::io::BufWriter::new(file))
        })?;
        let mut receipt = json!({
            "pane": pane,
            "connection_generation": generation,
            "endpoint": snapshot.header.endpoint,
            "source": snapshot.header.source,
            "snapshot_path": output_file,
        });
        if snapshot.header.dropped != 0 || snapshot.header.shortened {
            receipt["dropped_lines"] = json!(snapshot.header.dropped);
            receipt["some_lines_shortened"] = json!(snapshot.header.shortened);
        }
        Ok(receipt)
    })
    .await
    .context("Collecting the SSH log snapshot")?
}

async fn process_memory_receipt(
    pane: u64,
    generation: u64,
    output_file: Option<PathBuf>,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()> + Send + 'static,
) -> Result<Value> {
    let mut receipt = json!({ "pane": pane, "connection_generation": generation });
    if let Some(path) = output_file {
        let path = tokio::task::spawn_blocking(move || -> Result<_> {
            crate::transcript::save_with(&path, false, |file| write(file))?;
            Ok(path)
        })
        .await??;
        receipt["report_path"] = json!(path);
    } else {
        let mut data = Vec::new();
        write(&mut data)?;
        receipt["report"] = serde_json::from_slice(&data)?;
    }
    Ok(receipt)
}

fn oom_log_options(
    history: &SavedHistory,
    increase: OomIncrease,
    original_timestamps: bool,
) -> Result<health_log::Options> {
    let boot = history
        .boot_id
        .as_deref()
        .and_then(JournalBootId::from_kernel_id)
        .context("The recorded OOM increase needs a Linux boot ID")?;
    let range = increase
        .range()
        .context("Invalid recorded OOM probe window")?;
    Ok(health_log::Options {
        source: health_log::Source::Kernel {
            severity: JournalSeverity::All,
            boot: Some(boot.as_str().into()),
        },
        range: Some(range.into()),
        original_timestamps,
    })
}

async fn save_recorded_oom_evidence(
    target: HealthTarget,
    frozen_history: Option<Vec<u8>>,
    path: PathBuf,
) -> Result<Value> {
    let bytes = frozen_history.context("The completed SSH Health recording is unavailable")?;
    let (_cancel, canceled) = oneshot::channel();
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let history = SavedHistory::parse(&bytes)?;
        let Some((age, increase)) = latest_increase(&history) else {
            return Ok(json!({ "status": "no-recorded-increase" }));
        };
        let options = oom_log_options(&history, increase, false)?;
        let mut snapshot = health_log::Snapshot::collect(target, options, canceled)?;
        let mut journal = tempfile::tempfile()?;
        snapshot.write(std::io::BufWriter::new(&mut journal))?;
        crate::transcript::save_with(&path, false, |file| {
            oom_bundle::write(file, &bytes, &mut journal, age)
                .map_err(|error| std::io::Error::other(format!("{error:#}")))
        })?;
        Ok(json!({
            "status": "saved",
            "path": path,
            "seconds_before_latest_interval": age,
            "oom_increase": SavedOomIncrease::from(increase),
        }))
    })
    .await
    .context("Collecting the recorded OOM evidence")?
}

fn first_service_run_window(
    list: &ServiceRunList,
    invocation: &InvocationId,
    duration: TimeDelta,
) -> Result<LogRange> {
    let run = list
        .runs
        .iter()
        .find(|run| run.id == *invocation)
        .with_context(|| {
            format!(
                "Invocation {} is absent from the bounded service-run listing. Supply explicit capture windows to compare an older invocation.",
                invocation.as_str()
            )
        })?;
    LogRange::starting_at(run.first, duration)
}

async fn first_service_run_windows(
    [
        (before_target, before_unit, before_id),
        (after_target, after_unit, after_id),
    ]: [(&HealthTarget, &ServiceUnit, &InvocationId); 2],
    shared_listing: bool,
    duration: TimeDelta,
) -> Result<[LogRange; 2]> {
    let before_runs = before_target
        .service_runs(before_unit)
        .await
        .context("Listing Before service runs")?;
    let before = first_service_run_window(&before_runs, before_id, duration)
        .context("Resolving the Before service-run window")?;
    let after_runs = if shared_listing {
        before_runs
    } else {
        after_target
            .service_runs(after_unit)
            .await
            .context("Listing After service runs")?
    };
    let after = first_service_run_window(&after_runs, after_id, duration)
        .context("Resolving the After service-run window")?;
    Ok([before, after])
}

pub(super) struct CpuCommandReview<'a> {
    pub generation: NonZeroU64,
    pub review_id: &'a str,
    pub job_id: &'a str,
}

pub(super) struct CpuProfileReview<'a> {
    pub generation: NonZeroU64,
    pub process_start_ticks: u64,
    pub job_id: Option<&'a str>,
}

impl CapturePaths {
    fn check_report_destination(&self, artifact: &str) -> Result<()> {
        if let Some(report) = &self.report {
            ensure!(
                report != &self.capture,
                "Choose separate capture and report files"
            );
            diagnostic_destination(report, artifact)?;
        }
        Ok(())
    }
}

async fn append_capture_report(
    result: &mut Value,
    path: Option<PathBuf>,
    artifact: &'static str,
    save: impl FnOnce(&Path) -> Result<()> + Send + 'static,
) {
    let Some(path) = path else { return };
    let destination = path.clone();
    let saved = tokio::task::spawn_blocking(move || save(&destination))
        .await
        .with_context(|| format!("Writing the {artifact}"))
        .and_then(|saved| saved);
    match saved {
        Ok(()) => result["report_path"] = json!(path),
        Err(error) => result["report_error"] = json!(format!("{error:#}")),
    }
}

async fn publish_cpu_profile(
    profile: Recording,
    paths: CapturePaths,
    mut result: Value,
) -> Result<Value> {
    let path = paths.capture;
    let (path, summary) = tokio::task::spawn_blocking(move || -> Result<_> {
        let summary = profile.save(&path)?;
        Ok((path, summary))
    })
    .await??;
    result["profile_path"] = json!(path);
    result["summary"] = json!(summary);
    append_capture_report(
        &mut result,
        paths.report,
        "CPU profile report",
        move |path| {
            summary
                .capture_report
                .context("CPU profile capture metadata unavailable")?
                .save(path)
        },
    )
    .await;
    Ok(result)
}

impl Registry {
    pub(super) async fn compare_ssh_watch_journals(
        &self,
        request: WatchJournalComparison,
    ) -> Result<Value> {
        let WatchJournalComparison {
            pane,
            connection_generation,
            after_pane,
            after_connection_generation,
            watch_comparison,
            watch,
            before_round,
            after_round,
            window_seconds,
            source,
            severity,
            include_source_watches,
            output_file,
        } = request;
        let (path, single_watch) = match (watch_comparison, watch) {
            (Some(path), None) => (path, false),
            (None, Some(path)) => (path, true),
            _ => anyhow::bail!("Choose one saved SSH Health watch or watch comparison"),
        };
        ensure!(
            path.is_absolute(),
            "Choose an absolute path to the saved watch evidence"
        );
        source.options(severity, None, None).validate()?;
        diagnostic_destination(&output_file, "SSH log comparison bundle")?;
        let before = self
            .ssh_health_target(pane, connection_generation)
            .await
            .context("Selecting the Before SSH pane")?;
        let generation = NonZeroU64::new(before.connection_generation())
            .context("Missing SSH connection generation")?;
        let after_pane = after_pane.map_or(pane, NonZeroU64::get);
        let after_generation = if after_pane == pane {
            ensure!(
                after_connection_generation.is_none_or(|expected| expected == generation),
                "Before and After must use the same connection when they share a pane"
            );
            Some(generation)
        } else {
            after_connection_generation
        };
        let after = self
            .ssh_health_target(after_pane, after_generation)
            .await
            .context("Selecting the After SSH pane")?;
        let [endpoint, after_endpoint] = [&before, &after].map(|target| {
            let (host, user, port) = target.endpoint();
            crate::diagnostic_text::ssh_endpoint(user, host, port)
        });
        ensure!(
            !single_watch
                || before_round != after_round
                || crate::ssh::Endpoint::from_display(&endpoint)
                    != crate::ssh::Endpoint::from_display(&after_endpoint),
            "Choose distinct SSH endpoints when comparing the same saved watch round"
        );
        let after_generation = after.connection_generation();
        let (_before_cancel, before_canceled) = oneshot::channel();
        let (_after_cancel, after_canceled) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let evidence_directory = include_source_watches.then(tempfile::tempdir).transpose()?;
            let evidence_path = evidence_directory
                .as_ref()
                .map(|dir| dir.path().join("source-watch.json"));
            let mut evidence_file = evidence_path.as_ref().map(File::create_new).transpose()?;
            let [before_capture, after_capture] = if single_watch {
                let watch = WatchDocument::load(&path)?;
                let captures = [
                    watch.journal_capture(
                        ArchiveSide::Before,
                        before_round,
                        &endpoint,
                        window_seconds,
                    )?,
                    watch.journal_capture(
                        ArchiveSide::After,
                        after_round,
                        &after_endpoint,
                        window_seconds,
                    )?,
                ];
                if let Some(file) = &mut evidence_file {
                    watch
                        .write_json(file)
                        .context("Retaining the source watch for the journal comparison")?;
                }
                captures
            } else {
                WatchComparison::archive_journal_captures(
                    &path,
                    [before_round, after_round],
                    [&endpoint, &after_endpoint],
                    window_seconds,
                    evidence_file.as_mut().map(|file| file as &mut dyn Write),
                )?
            };
            drop(evidence_file);
            let [before_range, after_range] = [before_capture.range, after_capture.range];
            let requests = [
                CaptureRequest {
                    target: before,
                    source: CaptureSource::WatchRoundJournal {
                        options: source.options(severity, None, Some(before_range)),
                        round: before_capture.round,
                    },
                    canceled: before_canceled,
                },
                CaptureRequest {
                    target: after,
                    source: CaptureSource::WatchRoundJournal {
                        options: source.options(severity, None, Some(after_range)),
                        round: after_capture.round,
                    },
                    canceled: after_canceled,
                },
            ];
            save_journal_archive(requests, &output_file, evidence_path.as_deref())?;
            Ok(json!({
                "pane": pane,
                "connection_generation": generation,
                "endpoint": endpoint,
                "after_pane": after_pane,
                "after_connection_generation": after_generation,
                "after_endpoint": after_endpoint,
                "before_round": before_round,
                "after_round": after_round,
                "window_seconds": window_seconds,
                "overlapping_windows": before_range.overlaps(after_range),
                "before_range": health_log::Bounds::from(before_range),
                "after_range": health_log::Bounds::from(after_range),
                "source": source,
                "severity": severity,
                "source_watches_attached": include_source_watches,
                "path": output_file,
            }))
        })
        .await
        .context("Saving the SSH watch journal comparison")?
    }

    pub(super) async fn compare_ssh_service_runs(
        &self,
        [before, after]: [ServiceRunSelection<'_>; 2],
        first_seconds: Option<NonZeroU64>,
        severity: JournalSeverity,
        output_file: PathBuf,
    ) -> Result<Value> {
        ensure!(
            first_seconds.is_none() || (before.range.is_none() && after.range.is_none()),
            "first_seconds cannot be combined with explicit capture windows"
        );
        let first_duration = first_seconds
            .map(|seconds| {
                i64::try_from(seconds.get())
                    .ok()
                    .and_then(TimeDelta::try_seconds)
                    .context("Invalid first-service-run duration")
            })
            .transpose()?;
        let before_unit =
            ServiceUnit::parse_instance(before.unit).context("Invalid Before service")?;
        let after_unit =
            ServiceUnit::parse_instance(after.unit).context("Invalid After service")?;
        let before_range = before
            .range
            .map(health_log::Bounds::range)
            .transpose()
            .context("Invalid Before capture window")?;
        let after_range = after
            .range
            .map(health_log::Bounds::range)
            .transpose()
            .context("Invalid After capture window")?;
        let same_pane = before.pane == after.pane;
        let [before_id, after_id] = InvocationId::parse_pair(
            [before.invocation, after.invocation],
            same_pane && before_unit == after_unit && before_range == after_range,
        )?;
        diagnostic_destination(&output_file, "SSH log comparison bundle")?;
        let before_target = self
            .ssh_health_target(before.pane, before.generation)
            .await
            .context("Selecting the Before SSH pane")?;
        let generation = NonZeroU64::new(before_target.connection_generation())
            .context("Missing SSH connection generation")?;
        let after_generation = if same_pane {
            ensure!(
                after
                    .generation
                    .is_none_or(|expected| expected == generation),
                "Before and After must use the same connection when they share a pane"
            );
            Some(generation)
        } else {
            after.generation
        };
        let after_target = self
            .ssh_health_target(after.pane, after_generation)
            .await
            .context("Selecting the After SSH pane")?;
        let [before_range, after_range] = if let Some(duration) = first_duration {
            first_service_run_windows(
                [
                    (&before_target, &before_unit, &before_id),
                    (&after_target, &after_unit, &after_id),
                ],
                same_pane && before_unit == after_unit,
                duration,
            )
            .await?
            .map(Some)
        } else {
            [before_range, after_range]
        };
        let (_before_cancel, before_canceled) = oneshot::channel();
        let (_after_cancel, after_canceled) = oneshot::channel();
        let mut receipt = json!({
            "pane": before.pane,
            "connection_generation": generation,
            "unit": before_unit.name(),
            "before": before_id.as_str(),
            "after": after_id.as_str(),
            "after_pane": after.pane,
            "after_connection_generation": after_target.connection_generation(),
            "after_unit": after_unit.name(),
            "severity": severity,
            "path": output_file,
        });
        if let Some(first_seconds) = first_seconds {
            receipt["first_seconds"] = json!(first_seconds);
        }
        if let Some(range) = before_range {
            receipt["before_range"] = json!(health_log::Bounds::from(range));
        }
        if let Some(range) = after_range {
            receipt["after_range"] = json!(health_log::Bounds::from(range));
        }
        let requests = [
            CaptureRequest {
                target: before_target,
                source: CaptureSource::ServiceRun {
                    unit: before_unit,
                    invocation: before_id,
                    severity,
                    range: before_range,
                },
                canceled: before_canceled,
            },
            CaptureRequest {
                target: after_target,
                source: CaptureSource::ServiceRun {
                    unit: after_unit,
                    invocation: after_id,
                    severity,
                    range: after_range,
                },
                canceled: after_canceled,
            },
        ];
        tokio::task::spawn_blocking(move || save_journal_archive(requests, &output_file, None))
            .await
            .context("Saving the SSH log comparison bundle")??;
        Ok(receipt)
    }

    pub(super) async fn ssh_health_service_runs(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        unit: &str,
    ) -> Result<Value> {
        let unit = ServiceUnit::parse_instance(unit)?;
        let target = self.ssh_health_target(pane, generation).await?;
        let generation = target.connection_generation();
        let result = target.service_runs(&unit).await?;
        let runs: Vec<_> = result
            .runs
            .iter()
            .map(|run| {
                json!({
                    "invocation_id": run.id.as_str(),
                    "first_entry": run.first.with_timezone(&Local).to_rfc3339_opts(SecondsFormat::Micros, false),
                    "last_entry": run.last.with_timezone(&Local).to_rfc3339_opts(SecondsFormat::Micros, false),
                })
            })
            .collect();
        Ok(json!({
            "pane": pane,
            "connection_generation": generation,
            "unit": unit.name(),
            "runs": runs,
            "scanned_records": result.scanned_records,
            "limited": result.limited,
        }))
    }

    pub(super) async fn ssh_health_timers(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        loaded_only: bool,
    ) -> Result<Value> {
        let target = self.ssh_health_target(pane, generation).await?;
        let inventory = target.systemd_timers(!loaded_only).await?;
        let timers: Vec<_> = inventory
            .rows
            .iter()
            .map(|timer| timer_value(timer, timer.installed.as_deref()))
            .collect();
        Ok(json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
            "endpoint": timer_endpoint(&target),
            "installed_complete": (!loaded_only).then_some(inventory.installed_complete),
            "timers": timers,
        }))
    }

    pub(super) async fn ssh_health_timer(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        unit: &str,
        calendar_rule: Option<NonZeroUsize>,
    ) -> Result<Value> {
        let unit = TimerUnit::parse_instance(unit)?;
        let target = self.ssh_health_target(pane, generation).await?;
        let details = target.systemd_timer_details(unit.name()).await?;
        let calendar_rules: Vec<_> = details.calendar_rules().collect();
        let calendar_preview = if let Some(rule) = calendar_rule {
            let expression = calendar_rules
                .get(rule.get() - 1)
                .context("The timer has no calendar rule with that number")?;
            let occurrences: Vec<_> = target
                .systemd_calendar(expression)
                .await?
                .into_iter()
                .map(timer_time)
                .collect();
            Some(json!({ "rule": rule, "expression": expression, "occurrences": occurrences }))
        } else {
            None
        };
        let rules: Vec<_> = details.rules.iter().map(|(directive, expression)| {
            json!({ "directive": directive, "expression": expression })
        }).collect();
        Ok(json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
            "endpoint": timer_endpoint(&target),
            "timer": timer_value(&details.timer, details.unit_state.as_deref()),
            "description": details.description,
            "runtime": {
                "load_state": details.load,
                "active_state": details.active,
                "substate": details.sub,
                "result": details.result,
            },
            "rules": rules,
            "calendar_rules": calendar_rules,
            "calendar_preview": calendar_preview,
            "settings": {
                "accuracy": details.accuracy,
                "randomized_delay": details.randomized_delay,
                "persistent": details.persistent,
                "wake_system": details.wake_system,
                "on_clock_change": details.on_clock_change,
                "on_timezone_change": details.on_timezone_change,
            },
            "unit_file": details.unit_file,
            "drop_ins": details.drop_in_paths,
        }))
    }

    pub(super) async fn wait_for_ssh_health(&self, request: WaitForSshHealth) -> Result<Value> {
        let (rule, streak) = request.prepare()?;
        if let Some(path) = &request.output_file {
            diagnostic_destination(path, "SSH Health snapshot")?;
        }
        let target = self
            .ssh_health_target(request.pane, request.connection_generation)
            .await?;
        let processes = if request.process_io {
            ProcessScope::Storage
        } else {
            request.processes.into()
        };
        let matched = target
            .wait_for_spike(
                rule,
                streak,
                Duration::from_secs(request.timeout_seconds),
                processes,
                Selectors {
                    mount_path: request.mount.as_deref(),
                    interface_name: request.interface.as_deref(),
                    device_name: request.device.as_deref(),
                },
            )
            .await?;
        let mut result = json!({
            "pane": request.pane,
            "connection_generation": target.connection_generation(),
            "samples": matched.samples,
            "sampled_at": matched.sampled_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
            "hit": matched.hit,
        });
        if streak.required() > 1 {
            result["consecutive"] = json!(streak.required());
        }
        if let Some(path) = request.output_file {
            result["snapshot_path"] = json!(save_health_snapshot(path, matched.report).await?);
        }
        Ok(result)
    }

    pub(super) async fn wait_for_docker_event(&self, request: WaitForDockerEvent) -> Result<Value> {
        let filter = request.prepare()?;
        let target = self
            .ssh_health_target(request.pane, request.connection_generation)
            .await?;
        let generation = target.connection_generation();
        let row = target
            .wait_for_new_docker_event(filter, Duration::from_secs(request.timeout_seconds))
            .await?;
        Ok(json!({
            "pane": request.pane,
            "connection_generation": generation,
            "event": {
                "kind": row.kind, "action": row.event.action, "id": row.id, "name": row.name,
                "scope": row.scope, "compose_project": row.compose_project, "compose_service": row.compose_service,
                "time": row.event.time.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)),
                "exit_code": row.event.exit_code, "signal": row.event.signal,
                "container_id": row.container_id().as_ref().map(ContainerId::full),
            }
        }))
    }

    pub(super) async fn wait_for_ssh_log(&self, request: WaitForSshLog) -> Result<Value> {
        use crate::ssh::health::log_snapshot::text::TimestampFormat;
        let ((command, docker), pattern) = request.prepare()?;
        if let Some(path) = &request.output_file {
            diagnostic_destination(path, "SSH log snapshot")?;
        }
        let target = self
            .ssh_health_target(request.pane, request.connection_generation)
            .await?;
        let generation = target.connection_generation();
        let destination = request
            .output_file
            .map(|path| {
                health_log::Snapshot::wait_header(
                    &target,
                    &request.source,
                    request.original_timestamps,
                )
                .map(|header| (path, header))
            })
            .transpose()?;
        let timestamps = if request.original_timestamps {
            TimestampFormat::Server
        } else {
            TimestampFormat::Windows
        };
        let (capture, byte) = target
            .wait_for_new_log_entry(
                command,
                docker,
                pattern,
                timestamps,
                Duration::from_secs(request.timeout_seconds),
            )
            .await?;
        let line = capture
            .lines
            .last()
            .context("Missing matching SSH log line")?;
        let mut reply = json!({
            "pane": request.pane, "connection_generation": generation, "source": request.source,
            "line_number": capture.first + capture.lines.len(), "line": timestamps.for_line(line),
            "match_start_byte": byte, "original_timestamps": request.original_timestamps,
        });
        if let Some((path, header)) = destination {
            reply["dropped_lines"] = json!(capture.first);
            reply["some_lines_shortened"] = json!(capture.shortened);
            reply["snapshot_path"] = json!(&path);
            tokio::task::spawn_blocking(move || {
                let mut snapshot = health_log::Snapshot::from_wait(header, capture);
                crate::transcript::save_with(&path, false, |file| {
                    snapshot.write(std::io::BufWriter::new(file))
                })
            })
            .await
            .context("Saving matched log snapshot")??;
        }
        Ok(reply)
    }

    pub(super) async fn ssh_health_log(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        command_id: Option<NonZeroU64>,
        mut options: health_log::Options,
        output_file: PathBuf,
    ) -> Result<Value> {
        options.validate()?;
        diagnostic_destination(&output_file, "SSH log snapshot")?;
        if let Some(id) = command_id {
            ensure!(
                options.range.is_none(),
                "Choose either a completed command or an explicit log range"
            );
            let generation =
                generation.context("A command log capture requires --connection-generation")?;
            let entry = self
                .retained_command(pane, id.get(), generation.get())
                .await?;
            options.range = Some(health_log::Bounds::cover_command(entry.timing)?);
        }
        let target = self.ssh_health_target(pane, generation).await?;
        let mut reply = save_ssh_health_log(pane, target, options, output_file).await?;
        if let Some(id) = command_id {
            reply["command_id"] = id.get().into();
        }
        Ok(reply)
    }

    pub(super) async fn ssh_health_oom_log(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        history_file: PathBuf,
        interval_age: Option<u64>,
        original_timestamps: bool,
        output_file: PathBuf,
    ) -> Result<Value> {
        diagnostic_destination(&output_file, "SSH log snapshot")?;
        ensure!(
            history_file.is_absolute(),
            "Choose an absolute SSH Health history path"
        );
        let history = tokio::task::spawn_blocking(move || SavedHistory::open(&history_file))
            .await
            .context("Loading the OOM history")??;
        let (age, increase) = select_increase(&history, interval_age)?;
        let options = oom_log_options(&history, increase, original_timestamps)?;
        let (host, user, port) = history.endpoint_parts();
        let target = self.ssh_health_target(pane, generation).await?;
        let (connected_host, connected_user, connected_port) = target.endpoint();
        ensure!(
            host.eq_ignore_ascii_case(connected_host)
                && user == connected_user
                && port == connected_port,
            "The selected SSH pane does not match the history endpoint {}",
            history.endpoint_label()
        );
        let mut reply = save_ssh_health_log(pane, target, options, output_file).await?;
        reply["seconds_before_latest_interval"] = age.into();
        reply["oom_increase"] = json!(SavedOomIncrease::from(increase));
        Ok(reply)
    }

    pub(super) async fn ssh_health_history(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        ensure!(pane > 0, "provide a positive pane ID");
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH Health history")?;
        }
        let (reply, response) = oneshot::channel();
        self.post_pane_request(
            pane,
            UiRequest::SshHealthHistory {
                pane,
                connection_generation: generation,
                output_file,
                reply,
            },
        );
        tokio::time::timeout(TIMEOUT + Duration::from_secs(10), response)
            .await
            .context("SSH Health history request timed out")?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    pub(super) async fn rustmush_tui_snapshot(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
    ) -> Result<Value> {
        let target = self.rustmush_tui_target(pane, generation).await?;
        let connection_generation = target.connection_generation();
        let snapshot = target.collect_rustmush_tui_snapshot().await?;
        Ok(json!({
            "pane": pane,
            "connection_generation": connection_generation,
            "snapshot": snapshot,
        }))
    }

    pub(super) async fn ssh_health_snapshot(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        processes: ProcessScope,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH Health snapshot")?;
        }
        let target = self.ssh_health_target(pane, generation).await?;
        let connection_generation = target.connection_generation();
        let report = target.collect_report(processes).await?;
        if let Some(path) = output_file {
            let path = save_health_snapshot(path, report).await?;
            Ok(
                json!({ "pane": pane, "connection_generation": connection_generation, "snapshot_path": path }),
            )
        } else {
            Ok(
                json!({ "pane": pane, "connection_generation": connection_generation, "snapshot": report.document() }),
            )
        }
    }

    pub(super) async fn ssh_docker_usage_snapshot(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        scope: DockerUsageScope,
        sort: DockerUsageSort,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        if let Some(path) = &output_file {
            diagnostic_destination(path, "Docker usage snapshot")?;
        }
        let target = self.ssh_health_target(pane, generation).await?;
        let connection_generation = target.connection_generation();
        let report = target.capture_docker_usage(scope, sort).await?;
        if let Some(path) = output_file {
            let path = tokio::task::spawn_blocking(move || -> Result<_> {
                crate::transcript::save_with(&path, false, |file| report.write(file))?;
                Ok(path)
            })
            .await??;
            Ok(
                json!({ "pane": pane, "connection_generation": connection_generation, "snapshot_path": path }),
            )
        } else {
            Ok(
                json!({ "pane": pane, "connection_generation": connection_generation, "snapshot": report }),
            )
        }
    }

    pub(super) async fn ssh_docker_usage_record(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        scope: DockerUsageScope,
        sort: DockerUsageSort,
        seconds: u64,
        output_file: PathBuf,
    ) -> Result<Value> {
        validate_record_duration(seconds)?;
        diagnostic_destination(&output_file, "Docker usage recording")?;
        let target = self.ssh_health_target(pane, generation).await?;
        let connection_generation = target.connection_generation();
        let recording = target.record_docker_usage(scope, sort, seconds).await?;
        tokio::task::spawn_blocking(move || {
            crate::transcript::save_with(&output_file, false, |file| recording.write(file))?;
            Ok(json!({
                "pane": pane,
                "connection_generation": connection_generation,
                "recording_path": output_file,
                "scheduled_samples": recording.scheduled_samples(),
                "captured_samples": recording.captured_samples(),
            }))
        })
        .await?
    }

    pub(super) async fn ssh_check_docker_usage_repeat(
        &self,
        request: DockerUsageRepeatRequest,
    ) -> Result<Value> {
        let DockerUsageRepeatRequest {
            pane,
            connection_generation,
            baseline,
            budgets,
            match_replacements_by_name,
            output_file,
        } = request;
        validate_recording_budgets(&budgets)?;
        ensure!(
            baseline.is_absolute(),
            "Choose an absolute Docker baseline path"
        );
        let (baseline_path, before, output_file) = tokio::task::spawn_blocking(move || {
            diagnostic_destination(&output_file, "checked Docker recording archive")?;
            let before = DockerUsageRecording::open(&baseline)
                .context("Opening the Docker baseline recording")?;
            Ok::<_, anyhow::Error>((baseline, before, output_file))
        })
        .await
        .context("Reading the saved Docker baseline")??;

        let target = self.ssh_health_target(pane, connection_generation).await?;
        let generation = target.connection_generation();
        let (host, user, port) = target.endpoint();
        let endpoint = before.endpoint();
        ensure!(
            endpoint.host == host && endpoint.user == user && endpoint.port == port,
            "The selected SSH pane does not match the Docker baseline endpoint {}",
            crate::diagnostic_text::safe_text(&crate::diagnostic_text::ssh_endpoint(
                &endpoint.user,
                &endpoint.host,
                endpoint.port,
            ))
        );
        let duration_seconds = before.duration_seconds();
        let sort = before.sort();
        let after = target
            .record_docker_usage(before.scope().clone(), sort, duration_seconds)
            .await
            .context("Repeating the Docker baseline capture")?;
        let cancel_archive = CancelDiagnosticArchive(TransferCancel::default());
        let cancel = cancel_archive.0.clone();
        tokio::task::spawn_blocking(move || {
            let archive = before.checked_comparison_archive(
                &after,
                [&baseline_path, Path::new("candidate.json")],
                RecordingComparisonOptions {
                    filter: "",
                    sort,
                    match_replacements_by_name,
                },
                &budgets,
            )?;
            let gate = archive
                .gate()
                .context("The Docker archive has no recorded budget verdict")?;
            crate::transcript::save_with_before_publish(
                &output_file,
                false,
                |file| archive.write(file),
                || {
                    ensure!(
                        !cancel.is_cancelled(),
                        "Saving the checked Docker archive was canceled"
                    );
                    Ok(())
                },
            )?;
            Ok(json!({
                "pane": pane,
                "connection_generation": generation,
                "endpoint": before.endpoint(),
                "scope": before.scope(),
                "sort": sort,
                "duration_seconds": duration_seconds,
                "scheduled_samples": after.scheduled_samples(),
                "captured_samples": after.captured_samples(),
                "outcome": gate.outcome,
                "budgets": gate.budgets,
                "path": output_file,
            }))
        })
        .await
        .context("Saving the checked Docker recording archive")?
    }

    pub(super) async fn compare_ssh_docker_peak_evidence(
        &self,
        request: DockerPeakEvidenceRequest,
    ) -> Result<Value> {
        let DockerPeakEvidenceRequest {
            pane,
            connection_generation,
            before,
            after,
            before_id,
            after_id,
            metric,
            maximum,
            source,
            output_file,
        } = request;
        ensure!(
            before.is_absolute() && after.as_ref().is_none_or(|path| path.is_absolute()),
            "Choose absolute paths for the Docker recordings or comparison archive"
        );
        let before_id = ContainerId::parse(before_id).context("Invalid Before container ID")?;
        let after_id = after_id
            .map(ContainerId::parse)
            .transpose()
            .context("Invalid After container ID")?
            .unwrap_or_else(|| before_id.clone());
        let before_target = self.ssh_health_target(pane, connection_generation).await?;
        let generation = NonZeroU64::new(before_target.connection_generation())
            .context("Missing SSH connection generation")?;
        let after_target = self.ssh_health_target(pane, Some(generation)).await?;
        let (_cancel_before, before_canceled) = oneshot::channel();
        let (_cancel_after, after_canceled) = oneshot::channel();
        let cancel_capture = CancelDiagnosticArchive(TransferCancel::default());
        let cancel = cancel_capture.0.clone();
        tokio::task::spawn_blocking(move || {
            let artifact = "Docker peak evidence comparison bundle";
            diagnostic_destination(&output_file, artifact)?;
            let plan = DockerPeakEvidencePlan::open(
                &before,
                after.as_deref(),
                [&before_id, &after_id],
                DockerBudget { metric, maximum },
            )?;
            let (host, user, port) = before_target.endpoint();
            ensure!(
                plan.endpoint.host.eq_ignore_ascii_case(host)
                    && plan.endpoint.user == user
                    && plan.endpoint.port == port,
                "The selected SSH pane does not match the Docker recording endpoint {}",
                crate::diagnostic_text::safe_text(&crate::diagnostic_text::ssh_endpoint(
                    &plan.endpoint.user,
                    &plan.endpoint.host,
                    plan.endpoint.port,
                ))
            );
            let endpoint = json!({ "host": host, "user": user, "port": port });
            let [before_info, after_info] = plan.samples.each_ref().map(|capture| {
                json!({
                    "container_id": capture.id.full(),
                    "sampled_at": capture.sample.sampled_at.to_rfc3339_opts(SecondsFormat::AutoSi, true),
                    "offset_seconds": capture.sample.offset_seconds,
                    "range": health_log::Bounds::from(capture.range),
                })
            });
            let capture_request = |target, capture: DockerPeakEvidenceSample, canceled| {
                let DockerPeakEvidenceSample { id, range, sample } = capture;
                let source = match source {
                    DockerPeakEvidenceSource::Logs => CaptureSource::DockerSample { id, range, sample },
                    DockerPeakEvidenceSource::Events => CaptureSource::DockerSampleEvents { id, range, sample },
                };
                CaptureRequest { target, source, canceled }
            };
            let [before_sample, after_sample] = plan.samples;
            let requests = [
                capture_request(before_target, before_sample, before_canceled),
                capture_request(after_target, after_sample, after_canceled),
            ];
            save_live_archive(requests, &output_file, None, &cancel)?;
            Ok(json!({
                "pane": pane,
                "connection_generation": generation,
                "endpoint": endpoint,
                "source": source,
                "metric": metric,
                "verdict": plan.verdict,
                "before": before_info,
                "after": after_info,
                "path": output_file,
            }))
        })
        .await
        .context("Saving the Docker peak evidence comparison")?
    }

    pub(super) async fn get_retained_group_rollout(
        &self,
        window_id: WindowId,
        tab_id: u64,
    ) -> Result<Value> {
        let (reply, response) = oneshot::channel();
        self.window_ui(window_id)?(UiRequest::GetRetainedSshGroupHealthRolloutSetup {
            tab_id,
            reply,
        });
        let retained = tokio::time::timeout(TIMEOUT, response)
            .await
            .context("Timed out reading the retained SSH group Health rollout setup")?
            .context("The SSH group window closed while reading its rollout setup")?
            .map_err(anyhow::Error::msg)?;
        Ok(json!({
            "window_id": window_id,
            "tab_id": tab_id,
            "baseline": retained.baseline.as_ref(),
            "policy": retained.policy,
            "roster_token": retained.roster_token,
        }))
    }

    pub(super) async fn ssh_group_health_snapshot(
        &self,
        window_id: WindowId,
        tab_id: u64,
        timeout_seconds: u64,
        output_file: Option<PathBuf>,
        scope: GroupHealthScope<'_>,
    ) -> Result<Value> {
        let timeout = crate::ssh::health::group::validate_snapshot_timeout(timeout_seconds)?;
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH group Health report")?;
        }
        let deadline = scope
            .wait_connected_seconds
            .map(validate_connection_wait)
            .transpose()?
            .map(|wait| tokio::time::Instant::now() + wait);
        if deadline.is_some() {
            ensure!(
                scope.expected_roster.is_some(),
                "Waiting for SSH Health connections requires a pinned group roster"
            );
        }
        let timeout_error = "Timed out waiting for all SSH Health connections";
        let (plan, roster_token) = loop {
            ensure!(
                deadline.is_none_or(|deadline| tokio::time::Instant::now() < deadline),
                "{timeout_error}"
            );
            let reading = self.group_health_plan(window_id, tab_id);
            let plan = if let Some(deadline) = deadline {
                tokio::time::timeout_at(deadline, reading)
                    .await
                    .context(timeout_error)??
            } else {
                reading.await?
            };
            let roster_token = plan.roster_token()?;
            scope.check(&plan, &roster_token)?;
            let Some(deadline) = deadline else {
                break (plan, roster_token);
            };
            if plan.hosts.iter().all(|host| host.source.is_ok()) {
                break (plan, roster_token);
            }
            let next = tokio::time::Instant::now() + Duration::from_millis(250);
            tokio::time::sleep_until(next.min(deadline)).await;
        };
        let report = plan.collect(timeout).await?;
        if let Some(path) = output_file {
            let path = tokio::task::spawn_blocking(move || -> Result<_> {
                crate::transcript::save_with(&path, false, |file| report.write(file))?;
                Ok(path)
            })
            .await??;
            Ok(json!({ "window_id": window_id, "tab_id": tab_id, "snapshot_path": path }))
        } else {
            Ok(json!({
                "window_id": window_id,
                "tab_id": tab_id,
                "snapshot": report,
                "roster_token": roster_token,
            }))
        }
    }

    async fn group_health_plan(&self, window: WindowId, tab_id: u64) -> Result<SnapshotPlan> {
        let (reply, response) = oneshot::channel();
        self.window_ui(window)?(UiRequest::GetSshGroupHealthPlan { tab_id, reply });
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("Timed out reading the SSH group Health roster")?
            .context("The SSH group window closed during roster selection")?
            .map_err(anyhow::Error::msg)
    }

    pub(super) async fn ssh_health_record(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        seconds: u64,
        output_file: Option<PathBuf>,
        oom_evidence_file: Option<PathBuf>,
    ) -> Result<Value> {
        validate_record_duration(seconds)?;
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH Health history")?;
        }
        if let Some(path) = &oom_evidence_file {
            ensure!(
                output_file.as_ref() != Some(path),
                "Choose separate history and OOM evidence files"
            );
            diagnostic_destination(path, "SSH OOM evidence bundle")?;
        }
        let target = self.ssh_health_target(pane, generation).await?;
        let generation = target.connection_generation();
        let recording = target.record(seconds).await?;
        let (reply, response) = oneshot::channel();
        self.post_pane_request(
            pane,
            UiRequest::SshHealthRecording {
                pane,
                generation,
                recording,
                output_file,
                freeze_history: oom_evidence_file.is_some(),
                reply,
            },
        );
        let HealthRecordingResult {
            mut receipt,
            frozen_history,
        } = tokio::time::timeout(TIMEOUT + Duration::from_secs(10), response)
            .await
            .context("Writing the SSH Health recording timed out")?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)?;
        if let Some(path) = oom_evidence_file {
            receipt["oom_evidence"] =
                match save_recorded_oom_evidence(target, frozen_history, path).await {
                    Ok(result) => result,
                    Err(error) => json!({"status": "failed", "error": format!("{error:#}")}),
                };
        }
        Ok(receipt)
    }

    pub(super) async fn ssh_descriptor_record(
        &self,
        pane: u64,
        generation: NonZeroU64,
        (pid, started): (NonZeroU32, u64),
        seconds: u64,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        validate_record_duration(seconds)?;
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH descriptor history")?;
        }
        let target = self.ssh_health_target(pane, Some(generation)).await?;
        let report = target
            .record_descriptor_history(pid, started, seconds)
            .await?;
        let generation = target.connection_generation();
        let mut receipt = json!({"pane": pane, "connection_generation": generation});
        if let Some(end) = report
            .current
            .descriptor_history
            .as_ref()
            .and_then(|history| history.termination)
        {
            receipt["termination"] = json!(end);
        }
        if let Some(path) = output_file {
            let path = tokio::task::spawn_blocking(move || -> Result<_> {
                crate::transcript::save_with(&path, false, |file| {
                    serde_json::to_writer_pretty(&mut *file, &report.document())
                        .map_err(std::io::Error::other)?;
                    writeln!(file)
                })?;
                Ok(path)
            })
            .await??;
            receipt["report_path"] = json!(path);
        } else {
            receipt["report"] = report.document();
        }
        Ok(receipt)
    }

    pub(super) async fn ssh_process_storage_record(
        &self,
        pane: u64,
        generation: NonZeroU64,
        (pid, started): (NonZeroU32, u64),
        seconds: u64,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        validate_record_duration(seconds)?;
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH process storage I/O history")?;
        }
        let target = self.ssh_health_target(pane, Some(generation)).await?;
        let report = target
            .record_process_storage_history(pid, started, seconds)
            .await?;
        let mut receipt = json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
        });
        if let Some(end) = report.termination {
            receipt["termination"] = json!(end);
        }
        if let Some(path) = output_file {
            let path = tokio::task::spawn_blocking(move || -> Result<_> {
                crate::transcript::save_with(&path, false, |file| report.write(file))?;
                Ok(path)
            })
            .await??;
            receipt["report_path"] = json!(path);
        } else {
            receipt["report"] = serde_json::to_value(report)?;
        }
        Ok(receipt)
    }

    pub(super) async fn ssh_process_threads(
        &self,
        pane: u64,
        generation: NonZeroU64,
        (pid, started): (NonZeroU32, u64),
    ) -> Result<Value> {
        let target = self.ssh_health_target(pane, Some(generation)).await?;
        let sample = target.process_threads_sample(pid, started).await?;
        let threads: Vec<_> = sample
            .threads
            .iter()
            .map(|thread| {
                json!({
                    "tid": thread.tid,
                    "thread_start_ticks": thread.started,
                    "name": thread.name,
                    "state": thread.state,
                    "cpu_tenths_percent": thread.cpu_tenths_percent,
                    "last_cpu": thread.last_cpu,
                })
            })
            .collect();
        Ok(json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
            "process_pid": pid,
            "process_start_ticks": started,
            "interval_ms": sample.interval.as_millis(),
            "partial": sample.partial,
            "threads": threads,
        }))
    }

    pub(super) async fn ssh_process_memory_snapshot(
        &self,
        pane: u64,
        generation: NonZeroU64,
        (pid, started): (NonZeroU32, u64),
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH process memory report")?;
        }
        let target = self.ssh_health_target(pane, Some(generation)).await?;
        let report = target.collect_process_memory_report(pid, started).await?;
        process_memory_receipt(
            pane,
            target.connection_generation(),
            output_file,
            move |output| report.write(output).map_err(std::io::Error::other),
        )
        .await
    }

    pub(super) async fn ssh_process_memory_record(
        &self,
        pane: u64,
        generation: NonZeroU64,
        (pid, started): (NonZeroU32, u64),
        seconds: u64,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        validate_record_duration(seconds)?;
        if let Some(path) = &output_file {
            diagnostic_destination(path, "SSH process memory history")?;
        }
        let target = self.ssh_health_target(pane, Some(generation)).await?;
        let history = target
            .record_process_memory_history(pid, started, seconds)
            .await?;
        let termination = history.termination();
        let mut receipt = process_memory_receipt(
            pane,
            target.connection_generation(),
            output_file,
            move |output| history.write(output),
        )
        .await?;
        if let Some(end) = termination {
            receipt["termination"] = json!(end);
        }
        Ok(receipt)
    }

    async fn ssh_health_target(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
    ) -> Result<HealthTarget> {
        ensure!(pane > 0, "provide a positive pane ID");
        let (reply, response) = oneshot::channel();
        self.pane(pane)?
            .input
            .send(Command::SshHealthTarget { generation, reply })
            .context("The selected pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("The pane did not respond to the SSH Health request")?
            .context("The selected pane is closed")?
            .map_err(anyhow::Error::msg)
    }

    pub(super) async fn rustmush_tui_target(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
    ) -> Result<HealthTarget> {
        ensure!(pane > 0, "provide a positive pane ID");
        let (reply, response) = oneshot::channel();
        self.pane(pane)?
            .input
            .send(Command::RustmushTuiTarget { generation, reply })
            .context("The selected pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("The pane did not respond to the RustMUSH TUI snapshot request")?
            .context("The selected pane is closed")?
            .map_err(anyhow::Error::msg)
    }

    pub(super) async fn linux_triage(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
        stream_kib: Option<usize>,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        let limit = match stream_kib {
            Some(kib) => crate::ssh::TriageStreamLimit::from_kib(kib)
                .context("Choose 16, 64 or 256 KiB per Linux triage stream")?,
            None => Default::default(),
        };
        if output_file.is_some() {
            ensure!(
                generation.is_some(),
                "Preview the selected SSH pane and provide its connection generation"
            );
        }
        let target = self
            .diagnostic_target(pane, generation)
            .await?
            .with_stream_limit(limit);
        let Some(path) = output_file else {
            return Ok(json!({ "pane": pane, "plan": target.preview() }));
        };
        TriageReport::check_destination(&path)?;
        let report = target.collect().await?;
        let path = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
            report.save(&path)?;
            Ok(path)
        })
        .await??;
        Ok(json!({ "pane": pane, "report_path": path }))
    }

    /// Collect and publish Linux triage for pinned SSH panes in the caller's order.
    /// Dropping the future aborts outstanding captures and cancels publication before the final check.
    pub async fn collect_linux_triage(
        &self,
        targets: Vec<LinuxTriageTarget>,
        output_directory: PathBuf,
    ) -> Result<LinuxTriageBatchReceipt> {
        validate_linux_triage_targets(&targets)?;
        let output_directory = tokio::task::spawn_blocking(move || {
            diagnostic_destination(&output_directory, "Linux triage output directory")?;
            Ok::<_, anyhow::Error>(output_directory)
        })
        .await
        .context("Checking the Linux triage output directory")??;

        // Resolve every pinned pane before starting any remote reads.
        let mut leases = tokio::task::JoinSet::new();
        for (index, selection) in targets.into_iter().enumerate() {
            let registry = self.clone();
            leases.spawn(async move {
                let pane = selection.pane.get();
                let target = registry
                    .diagnostic_target(pane, Some(selection.connection_generation))
                    .await
                    .with_context(|| format!("Selecting Linux triage pane {pane}"))?;
                Ok::<_, anyhow::Error>((index, selection, target))
            });
        }
        let mut prepared = Vec::new();
        while let Some(lease) = leases.join_next().await {
            let (index, selection, target) = lease.context("Resolving Linux triage panes")??;
            let plan = target.preview();
            prepared.push((index, selection, plan, target));
        }
        validate_linux_triage_endpoints(prepared.iter().map(|(_, _, plan, _)| plan))?;

        let mut workers = tokio::task::JoinSet::new();
        for (index, selection, plan, target) in prepared {
            let endpoint = crate::diagnostic_text::ssh_endpoint(&plan.user, &plan.host, plan.port);
            workers.spawn(async move {
                let result = target.collect().await;
                (
                    index,
                    fleet::Capture {
                        target: selection,
                        endpoint,
                        result,
                    },
                )
            });
        }
        let mut captures = Vec::new();
        while let Some(capture) = workers.join_next().await {
            captures.push(capture.context("Collecting Linux triage reports")?);
        }
        captures.sort_unstable_by_key(|(index, _)| *index);
        let captures = captures.into_iter().map(|(_, capture)| capture).collect();
        let cancel_archive = CancelDiagnosticArchive(TransferCancel::default());
        let cancel = cancel_archive.0.clone();
        tokio::task::spawn_blocking(move || fleet::publish(&output_directory, captures, &cancel))
            .await
            .context("Publishing the Linux triage reports")?
    }

    pub(super) async fn preview_cpu_profile(
        &self,
        pane: u64,
        options: CpuProfileOptions,
    ) -> Result<Value> {
        let target = self.diagnostic_target(pane, None).await?;
        let plan = target.preview_cpu_profile(options).await?;
        Ok(json!({ "pane": pane, "plan": plan }))
    }

    pub(super) async fn capture_cpu_profile(
        &self,
        pane: u64,
        options: CpuProfileOptions,
        review: CpuProfileReview<'_>,
        paths: CapturePaths,
        perf_data_file: Option<PathBuf>,
    ) -> Result<Value> {
        let options = options.validate_capture()?;
        Recording::check_destinations(
            &paths.capture,
            perf_data_file.as_deref(),
            paths.report.as_deref(),
        )?;
        let target = self
            .diagnostic_target(pane, Some(review.generation))
            .await?;
        let profile = match review.job_id {
            Some(job) => {
                target
                    .capture_registered_cpu_profile(
                        pane,
                        options,
                        review.process_start_ticks,
                        job,
                        perf_data_file,
                    )
                    .await?
            }
            None => {
                target
                    .capture_cpu_profile(options, review.process_start_ticks, perf_data_file, None)
                    .await?
            }
        };
        let mut result = json!({
            "pane": pane,
            "connection_generation": review.generation,
            "target_pid": options.target_pid,
        });
        if let Some(tid) = options.target_tid {
            result["target_tid"] = json!(tid);
            result["thread_start_ticks"] = json!(options.thread_start_ticks);
        }
        if let Some(job) = review.job_id {
            result["job_id"] = json!(job);
        }
        publish_cpu_profile(profile, paths, result).await
    }

    pub(super) async fn stop_cpu_profile(
        &self,
        pane: u64,
        generation: NonZeroU64,
        job_id: &str,
    ) -> Result<Value> {
        let target = self.diagnostic_target(pane, Some(generation)).await?;
        target.stop_cpu_profile_capture(pane, job_id)?;
        Ok(json!({ "pane": pane, "job_id": job_id, "stop_requested": true }))
    }

    pub(super) async fn preview_cpu_command(
        &self,
        pane: u64,
        options: CpuLaunchOptions,
    ) -> Result<Value> {
        let mut target = self.diagnostic_target(pane, None).await?;
        let plan = target.preview_cpu_launch(options).await?;
        Ok(json!({ "pane": pane, "plan": plan }))
    }

    pub(super) async fn capture_cpu_command(
        &self,
        pane: u64,
        options: CpuLaunchOptions,
        review: CpuCommandReview<'_>,
        paths: CapturePaths,
        perf_data_file: Option<PathBuf>,
    ) -> Result<Value> {
        Recording::check_destinations(
            &paths.capture,
            perf_data_file.as_deref(),
            paths.report.as_deref(),
        )?;
        let target = self
            .diagnostic_target(pane, Some(review.generation))
            .await?;
        let profile = target
            .capture_reviewed_cpu_launch(
                pane,
                options,
                review.review_id,
                review.job_id,
                perf_data_file,
            )
            .await?;
        publish_cpu_profile(
            profile,
            paths,
            json!({
                "pane": pane,
                "connection_generation": review.generation,
                "job_id": review.job_id,
            }),
        )
        .await
    }

    pub(super) async fn stop_cpu_command(
        &self,
        pane: u64,
        generation: NonZeroU64,
        job_id: &str,
    ) -> Result<Value> {
        let target = self.diagnostic_target(pane, Some(generation)).await?;
        target.stop_cpu_command_capture(pane, job_id)?;
        Ok(json!({ "pane": pane, "job_id": job_id, "stop_requested": true }))
    }

    pub(super) async fn preview_packet_capture(
        &self,
        pane: u64,
        options: PacketCaptureOptions,
    ) -> Result<Value> {
        let mut target = self.diagnostic_target(pane, None).await?;
        Ok(json!({ "pane": pane, "plan": target.preview_packet_capture(options, None).await? }))
    }

    pub(super) async fn check_diagnostic_tools(&self, pane: u64) -> Result<Value> {
        let mut target = self.diagnostic_target(pane, None).await?;
        let tools = target.check_diagnostic_tools().await?;
        Ok(json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
            "available": tools.available,
            "missing": tools.missing,
            "install_commands": tools.install_commands,
            "distribution": tools.distribution,
        }))
    }

    pub(super) async fn list_packet_interfaces(&self, pane: u64) -> Result<Value> {
        let mut target = self.diagnostic_target(pane, None).await?;
        let list = target.list_packet_interfaces().await?;
        Ok(json!({
            "pane": pane,
            "connection_generation": target.connection_generation(),
            "interfaces": list.interfaces,
            "truncated": list.truncated,
        }))
    }

    pub(super) async fn preview_syscall_capture(
        &self,
        pane: u64,
        options: SyscallOptions,
        selection: Option<SyscallSelection>,
    ) -> Result<Value> {
        if let Some(sample) = selection {
            sample.validate(&options)?;
        }
        let mut target = self
            .diagnostic_target(pane, selection.map(|s| s.connection_generation))
            .await?;
        let plan = target.preview_syscall_capture(options).await?;
        if let Some(sample) = selection {
            ensure!(
                plan.options
                    .target_pid
                    .is_some_and(|pid| plan.matches_process(pid, sample.process_start_ticks)),
                "The sampled process has changed. Refresh the SSH Health snapshot before tracing."
            );
            ensure!(
                sample.thread_start_ticks == plan.thread_start_ticks,
                "The sampled thread has changed. Refresh the process thread list before tracing."
            );
        }
        Ok(json!({ "pane": pane, "plan": plan }))
    }

    pub(super) async fn capture_syscalls(
        &self,
        pane: u64,
        options: SyscallOptions,
        generation: NonZeroU64,
        review_id: &str,
        job_id: &str,
        paths: CapturePaths,
    ) -> Result<Value> {
        paths.check_report_destination("syscall capture report")?;
        let target = self.diagnostic_target(pane, Some(generation)).await?;
        let capture = target
            .capture_syscalls(pane, options, review_id, job_id, paths.capture)
            .await?;
        let mut result = json!({ "pane": pane, "connection_generation": generation, "job_id": job_id, "capture": &capture });
        append_capture_report(
            &mut result,
            paths.report,
            "syscall capture report",
            move |path| capture.save_report(path),
        )
        .await;
        Ok(result)
    }

    pub(super) async fn stop_syscall_capture(
        &self,
        pane: u64,
        generation: NonZeroU64,
        job_id: &str,
    ) -> Result<Value> {
        let target = self.diagnostic_target(pane, Some(generation)).await?;
        target.stop_syscall_capture(pane, job_id)?;
        Ok(json!({ "pane": pane, "job_id": job_id, "stop_requested": true }))
    }

    pub(super) async fn capture_packets(
        &self,
        pane: u64,
        options: PacketCaptureOptions,
        connection_generation: NonZeroU64,
        review_id: &str,
        job_id: Option<String>,
        paths: CapturePaths,
    ) -> Result<Value> {
        paths.check_report_destination("packet capture report")?;
        let target = self
            .diagnostic_target(pane, Some(connection_generation))
            .await?;
        let job_id = job_id.unwrap_or_else(|| format!("{:032x}", rand::random::<u128>()));
        let capture = target
            .capture_packets(
                pane,
                options,
                (review_id, None),
                &job_id,
                paths.capture,
                CaptureStop::default(),
            )
            .await?;
        let mut result = json!({
            "pane": pane,
            "connection_generation": connection_generation,
            "job_id": job_id,
            "capture": &capture,
        });
        append_capture_report(
            &mut result,
            paths.report,
            "packet capture report",
            move |path| capture.save_report(path),
        )
        .await;
        Ok(result)
    }

    pub(super) async fn stop_packet_capture(
        &self,
        pane: u64,
        generation: NonZeroU64,
        job_id: &str,
    ) -> Result<Value> {
        let target = self.diagnostic_target(pane, Some(generation)).await?;
        target.stop_packet_capture(pane, job_id)?;
        Ok(json!({ "pane": pane, "job_id": job_id, "stop_requested": true }))
    }

    async fn diagnostic_target(
        &self,
        pane: u64,
        generation: Option<NonZeroU64>,
    ) -> Result<TriageTarget> {
        let (reply, response) = oneshot::channel();
        self.pane(pane)?
            .input
            .send(Command::TriageTarget { generation, reply })
            .context("The selected pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("The pane did not respond to the performance diagnostic request")?
            .context("The selected pane is closed")?
            .map_err(anyhow::Error::msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::spike::{Limit, Metric};

    #[test]
    fn memory_activity_pipe_requests_require_one_positive_rate_and_a_baseline() -> Result<()> {
        use crate::ssh::health::memory_activity::Metric as MemoryMetric;

        for (name, expected) in [
            ("swap-in", MemoryMetric::SwapIn),
            ("swap-out", MemoryMetric::SwapOut),
            ("major-page-faults", MemoryMetric::MajorFaults),
        ] {
            let mut wait: WaitForSshHealth = serde_json::from_value(json!({
                "pane": 4, "metric": name, "limit_thousandths": 200,
                "consecutive": 2, "timeout_seconds": 11
            }))?;
            let (rule, _) = wait.prepare()?;
            assert_eq!(rule.metric, Metric::MemoryActivity(expected));
            assert_eq!(rule.limit, Limit::Activity(200));
            wait.timeout_seconds = 10;
            assert!(wait.validate().is_err(), "{name}");
        }
        for (field, value) in [
            ("limit_thousandths", json!(null)),
            ("limit_thousandths", json!(0)),
            ("limit_basis_points", json!(100)),
            ("limit_bytes_per_second", json!(1)),
            ("limit_micros", json!(1)),
            ("at_most", json!(0)),
            ("device", json!("vda")),
            ("mount", json!("/")),
            ("interface", json!("eth0")),
        ] {
            let mut invalid = json!({"pane": 4, "metric": "swap-in", "limit_thousandths": 1});
            invalid[field] = value;
            let wait: WaitForSshHealth = serde_json::from_value(invalid)?;
            assert!(wait.validate().is_err(), "{field}");
        }
        let percent: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 4, "metric": "swap", "limit_basis_points": 5000, "limit_thousandths": 1
        }))?;
        assert!(percent.validate().is_err());
        Ok(())
    }

    #[test]
    fn available_ram_pipe_requests_require_only_an_absolute_byte_limit() -> Result<()> {
        let request = json!({
            "pane": 4, "metric": "ram-available", "at_most": 0,
            "consecutive": 3, "timeout_seconds": 11
        });
        for bytes in [0, 1, u64::MAX] {
            let mut valid = request.clone();
            valid["at_most"] = json!(bytes);
            let wait: WaitForSshHealth = serde_json::from_value(valid)?;
            let (rule, streak) = wait.prepare()?;
            assert_eq!(rule.metric, Metric::RamAvailable);
            assert_eq!(rule.limit, Limit::AtMost(bytes));
            assert_eq!(streak.required(), 3);
        }
        for (field, value) in [
            ("at_most", json!(null)),
            ("limit_basis_points", json!(50)),
            ("limit_bytes_per_second", json!(1)),
            ("limit_micros", json!(1)),
            ("device", json!("vda")),
            ("mount", json!("/")),
            ("interface", json!("eth0")),
            ("timeout_seconds", json!(10)),
        ] {
            let mut invalid = request.clone();
            invalid[field] = value;
            let wait: WaitForSshHealth = serde_json::from_value(invalid)?;
            assert!(wait.validate().is_err(), "{field}");
        }
        for invalid in [json!(-1), json!(1.5), json!("1GiB")] {
            let mut bad = request.clone();
            bad["at_most"] = invalid;
            assert!(serde_json::from_value::<WaitForSshHealth>(bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn disk_wait_pipe_requests_require_one_device_and_only_a_positive_time() -> Result<()> {
        let mut request: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 4, "metric": "disk-read-wait", "device": "vda", "limit_micros": 1
        }))?;
        let (rule, _) = request.prepare()?;
        assert_eq!(rule.metric, Metric::DeviceReadWait(None));
        assert_eq!(rule.limit, Limit::Micros(1));
        request.metric = "disk-write-wait".into();
        assert_eq!(request.prepare()?.0.metric, Metric::DeviceWriteWait(None));
        for (field, value) in [
            ("limit_micros", json!(null)),
            ("limit_micros", json!(0)),
            ("device", json!(null)),
            ("device", json!("/dev/vda")),
            ("limit_basis_points", json!(5000)),
            ("limit_bytes_per_second", json!(1)),
            ("at_most", json!(0)),
            ("mount", json!("/")),
            ("interface", json!("eth0")),
        ] {
            let mut invalid = serde_json::to_value(&request)?;
            invalid[field] = value;
            let wait: WaitForSshHealth = serde_json::from_value(invalid)?;
            assert!(wait.validate().is_err(), "{field}");
        }
        request.metric = "disk-busy".into();
        request.limit_basis_points = Some(5000);
        assert!(request.validate().is_err());
        Ok(())
    }

    #[test]
    fn disk_busy_pipe_requests_only_choose_any_device_when_the_name_is_omitted() -> Result<()> {
        let mut request: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 2, "metric": "disk-busy", "limit_basis_points": 7500
        }))?;
        let (rule, _) = request.prepare()?;
        assert_eq!(rule.metric, Metric::AnyDeviceBusy);
        assert_eq!(rule.limit, Limit::BasisPoints(7500));
        for name in [
            "vda",
            "nvme0n1",
            "dm-0",
            "cciss!c0d0",
            "any",
            &"x".repeat(63),
        ] {
            request.device = Some(name.to_owned());
            assert_eq!(request.prepare()?.0.metric, Metric::DeviceBusy(None));
        }
        for name in ["", "/dev/sda", "8:0", "*", "sda\0", "vda ", &"x".repeat(64)] {
            request.device = Some(name.to_owned());
            assert!(request.validate().is_err(), "{name:?}");
        }
        request.device = Some("vda".into());
        request.limit_bytes_per_second = Some(1);
        assert!(request.validate().is_err());
        request.limit_bytes_per_second = None;
        request.limit_basis_points = Some(7501);
        assert!(request.validate().is_err());
        request.limit_basis_points = Some(7500);
        request.metric = "core".into();
        assert!(request.validate().is_err());
        Ok(())
    }
}
