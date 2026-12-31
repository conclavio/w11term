pub(super) use super::quote;
use super::{ConnectionShare, Endpoint, ShareSlot};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use capture_job::CaptureStop;
use russh::{Channel, ChannelMsg, client};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path, time::Duration};
use tokio::sync::watch;

mod batch;
mod batch_comparison;
pub(super) mod capture_job;
pub(crate) mod capture_settings;
pub(crate) mod cpu_profile;
mod findings;
pub mod intervals;
mod log_streams;
pub(crate) mod packet_capture;
pub(super) mod pidstat;
pub(super) mod reviewed;
mod snapshots;
mod stream_limit;
pub use stream_limit::StreamLimit;
pub(crate) mod syscall_capture;
pub(crate) mod tool_help;
pub(crate) use batch::{BATCH_SUMMARY_NAME, batch_report_name};
pub use batch::{TriageBatch, TriageBatchOutcome, TriageBatchStatus, TriageBatchTarget};
pub use batch_comparison::{
    TriageBatchComparison, TriageBatchComparisonRow, TriageFleetBudgetIssue,
    TriageFleetBudgetLimit, TriageFleetBudgetReport, TriageFleetBudgetRow,
};
pub(crate) use findings::{
    CpuRows, DiskRows, InterfaceRows, IntervalIndex, NamedPeaks, PeakReading, Unit,
};
pub use findings::{Delta, Finding, Metric, Resource};

pub(crate) const DEADLINE: Duration = Duration::from_secs(60);
// The SSH diagnostic channel's own stderr is separate from the probe files.
const STREAM_BYTES: usize = 16 * 1024;
const PROGRESS_PREFIX: &[u8] = b"w11term-triage-progress\t";
// Each raw octet costs at most six JSON bytes (an escaped control) plus
// base64 for non-UTF-8 streams. Leave 8 MiB for metadata and findings,
// including four potentially full-length escaped device/interface names.
pub(crate) const REPORT_BYTES: u64 =
    (PROBES.len() * 2 * StreamLimit::MAX_BYTES * 8 + 8 * 1024 * 1024) as u64;
const REPORT_TOO_LARGE: &str = "The Linux triage report exceeds the file size limit";
const SUPERVISOR: &str = include_str!("triage-supervisor.sh");
const WORKER: &str = include_str!("triage-worker.sh");
// Keep the supervisor's utility search path and output conventions in a
// fresh exec. Pipefail preserves dmesg's status through the tail pipeline.
const RECHECK_PREFIX: &str = "/usr/bin/env -u BASH_ENV -u ENV -u POSIXLY_CORRECT PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C TZ=UTC bash -o pipefail -c ";
pub(crate) const PROBES: [(&str, &str, &str); 10] = [
    ("uptime", "uptime", "Load and uptime snapshot"),
    ("dmesg", "dmesg -T | tail -n 50", "Recent kernel messages"),
    (
        "vmstat",
        "vmstat 1 5",
        "First row is since boot, subsequent rows are interval samples",
    ),
    ("mpstat", "mpstat -P ALL 1 5", "Per-CPU interval samples"),
    ("pidstat", "pidstat 1 5", "Per-process interval samples"),
    (
        "iostat",
        "iostat -xz -y 1 5",
        "Extended disk interval samples",
    ),
    ("free", "free -m", "Memory snapshot"),
    ("sar-dev", "sar -n DEV 1 5", "Interface interval samples"),
    ("sar-tcp", "sar -n TCP,ETCP 1 5", "TCP interval samples"),
    ("top", "top -b -n 1 -w 120", "Batch process snapshot"),
];

pub struct Target {
    link: ConnectionShare,
    lease: watch::Receiver<()>,
    generation: u64,
    stream_limit: StreamLimit,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TriageTarget")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Target {
    pub fn connection_generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn new(slot: &ShareSlot, generation: u64) -> Result<Self> {
        let (link, lease) = slot
            .forward_lease(generation)
            .context("The SSH pane has no matching authenticated connection")?;
        Ok(Self {
            link,
            lease,
            generation,
            stream_limit: StreamLimit::default(),
        })
    }

    pub fn with_stream_limit(mut self, limit: StreamLimit) -> Self {
        self.stream_limit = limit;
        self
    }

    pub fn preview(&self) -> Plan {
        let (host, user, port, fingerprint) = self.link.verified_endpoint();
        Plan {
            connection_generation: self.generation,
            host: host.into(),
            user: user.into(),
            port,
            host_key_fingerprint: fingerprint.into(),
            deadline_seconds: DEADLINE.as_secs(),
            max_bytes_per_stream: self.stream_limit.bytes(),
            probes: PROBES.map(|(id, command, sampling)| Probe {
                id: id.into(),
                command: command.into(),
                sampling: sampling.into(),
                fallback_source: fallback_path(id).map(str::to_owned),
            }),
        }
    }

    pub(crate) async fn collect(self) -> Result<Report> {
        self.collect_report(None, None).await
    }

    async fn collect_report(
        mut self,
        stop: Option<&CaptureStop>,
        progress: Option<watch::Sender<usize>>,
    ) -> Result<Report> {
        let plan = self.preview();
        let mut stdout = ReportStream {
            progress,
            ..ReportStream::default()
        };
        self.run_diagnostic_to(
            "Linux triage",
            command(self.stream_limit),
            DEADLINE,
            self.stream_limit.wire_bytes(),
            &mut stdout,
            stop,
        )
        .await?;
        let collection = parse(&stdout.report, self.stream_limit)?;
        Ok(Report {
            version: 1,
            target: plan,
            findings: findings::summarize(&collection),
            collection,
        })
    }

    pub fn collect_blocking(self) -> Result<Report> {
        super::NETWORK.block_on(self.collect())
    }

    pub fn collect_blocking_with_stop(self, stop: &CaptureStop) -> Result<Report> {
        super::NETWORK.block_on(self.collect_report(Some(stop), None))
    }

    pub fn collect_blocking_with_progress(
        self,
        stop: &CaptureStop,
        progress: watch::Sender<usize>,
    ) -> Result<Report> {
        super::NETWORK.block_on(self.collect_report(Some(stop), Some(progress)))
    }

    async fn run_diagnostic(
        &mut self,
        operation: &str,
        command: String,
        deadline: Duration,
        stdout_limit: usize,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut stdout = Vec::new();
        let stderr = self
            .run_diagnostic_to(
                operation,
                command,
                deadline,
                stdout_limit,
                &mut stdout,
                None,
            )
            .await?;
        Ok((stdout, stderr))
    }

    async fn run_diagnostic_to(
        &mut self,
        operation: &str,
        command: String,
        deadline: Duration,
        stdout_limit: usize,
        stdout: &mut impl DiagnosticStdout,
        stop: Option<&CaptureStop>,
    ) -> Result<Vec<u8>> {
        let _busy = self.link.try_lock_diagnostic()?;
        let request = tokio::time::timeout(
            deadline,
            read_diagnostic(&self.link, operation, command, stdout_limit, stdout, stop),
        );
        tokio::select! {
            biased;
            _ = self.lease.changed() => bail!("The selected SSH connection closed or changed during {operation}"),
            result = request => result.with_context(|| {
                format!("{operation} exceeded its {}-second deadline", deadline.as_secs())
            })?,
        }
    }
}

pub(super) trait DiagnosticStdout: Send {
    fn write(&mut self, bytes: &[u8]) -> impl std::future::Future<Output = Result<()>> + Send;
}

impl DiagnosticStdout for Vec<u8> {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.extend_from_slice(bytes);
        Ok(())
    }
}

impl DiagnosticStdout for tokio::fs::File {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        tokio::io::AsyncWriteExt::write_all(self, bytes)
            .await
            .context("Staging the SSH output")
    }
}

#[derive(Default)]
struct ReportStream {
    report: Vec<u8>,
    receiving_report: bool,
    finished: [bool; PROBES.len()],
    progress: Option<watch::Sender<usize>>,
}

impl DiagnosticStdout for ReportStream {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.report.extend_from_slice(bytes);
        while !self.receiving_report {
            let Some(end) = self.report.iter().position(|&byte| byte == b'\n') else {
                ensure!(
                    self.report.len() <= 128,
                    "Invalid Linux triage progress or header"
                );
                break;
            };
            let Some(id) = self.report[..end].strip_prefix(PROGRESS_PREFIX) else {
                self.receiving_report = true;
                break;
            };
            let index = PROBES
                .iter()
                .position(|(name, _, _)| name.as_bytes() == id)
                .context("Unknown Linux triage progress probe")?;
            ensure!(
                !self.finished[index],
                "Duplicate Linux triage progress probe"
            );
            self.finished[index] = true;
            self.report.drain(..=end);
            if let Some(progress) = &self.progress {
                let count = self.finished.iter().filter(|&&done| done).count();
                progress.send_replace(count);
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Plan {
    pub connection_generation: u64,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub host_key_fingerprint: String,
    pub deadline_seconds: u64,
    pub max_bytes_per_stream: usize,
    pub probes: [Probe; PROBES.len()],
}

impl Plan {
    pub fn same_endpoint(&self, other: &Self) -> bool {
        self.matches_endpoint(
            &other.host,
            &other.user,
            other.port,
            &other.host_key_fingerprint,
        )
    }

    pub fn matches_endpoint(&self, host: &str, user: &str, port: u16, fingerprint: &str) -> bool {
        self.host_key_fingerprint == fingerprint
            && Endpoint::new(&self.user, &self.host, self.port) == Endpoint::new(user, host, port)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Probe {
    pub id: String,
    pub command: String,
    pub sampling: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback_source: Option<String>,
}

fn fallback_path(id: &str) -> Option<&'static str> {
    match id {
        "uptime" => Some("/proc/loadavg"),
        "free" => Some("/proc/meminfo"),
        "mpstat" => Some("/proc/stat"),
        "pidstat" => Some("/proc/PID/stat"),
        "vmstat" => Some("/proc/vmstat"),
        "iostat" => Some("/proc/diskstats"),
        "sar-dev" => Some("/proc/net/dev"),
        "sar-tcp" => Some("/proc/net/snmp"),
        _ => None,
    }
}

impl Probe {
    /// The optional measurement offered for this check in the reviewed plan.
    pub fn fallback_source(&self) -> Option<&'static str> {
        fallback_path(&self.id).filter(|&path| self.fallback_source.as_deref() == Some(path))
    }
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    version: u8,
    pub target: Plan,
    pub collection: Collection,
    #[serde(skip_deserializing)]
    pub findings: Vec<Finding>,
}

impl Report {
    /// Prepare a scratchpad draft from the local checklist only. The caller
    /// must separately verify the live report, connection and user approval.
    pub fn recheck_command(&self, index: usize) -> Option<String> {
        let &(id, command, _) = PROBES.get(index)?;
        let probe = self.target.probes.get(index)?;
        let sample = self.collection.samples.get(index)?;
        (sample.id == id && probe.id == id && probe.command == command)
            .then(|| format!("{RECHECK_PREFIX}{}", quote(command)))
    }

    /// Keep result labels and missing-tool hints readable for an exact
    /// built-in recheck. This is never used to reconstruct an exec request.
    pub fn recheck_label(command: &str) -> Option<&'static str> {
        let body = command.strip_prefix(RECHECK_PREFIX)?;
        PROBES
            .iter()
            .find_map(|&(_, probe, _)| (body == quote(probe)).then_some(probe))
    }

    fn pidstat_sample(&self) -> Option<&Sample> {
        self.collection
            .samples
            .iter()
            .find(|sample| sample.id == "pidstat" && sample.fallback_source().is_none())
    }

    pub fn pidstat_rows(&self) -> impl Iterator<Item = pidstat::PidstatRow<'_>> {
        pidstat::parse(self.pidstat_sample().map_or("", Sample::complete_stdout))
    }

    /// Number all reported intervals before filtering by process, including
    /// those without an active task. Returns the total and the numbered rows.
    pub fn pidstat_intervals(&self) -> (usize, Vec<(usize, pidstat::PidstatRow<'_>)>) {
        self.pidstat_sample()
            .map_or_else(Default::default, |sample| {
                pidstat::intervals(sample.complete_stdout(), !sample.ended_early())
            })
    }

    /// One measured interval from kernel counters. It has no UID or series
    /// of individual periods, so it cannot stand in for pidstat comparisons.
    pub fn process_interval(&self) -> Option<intervals::process::Interval<'_>> {
        self.collection
            .samples
            .iter()
            .find(|sample| sample.id == "pidstat")?
            .process_interval()
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::read(File::open(path)?)
    }

    fn read(file: File) -> Result<Self> {
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "Choose a regular triage report file");
        ensure!(metadata.len() <= REPORT_BYTES, REPORT_TOO_LARGE);
        let mut bytes = Vec::new();
        file.take(REPORT_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= REPORT_BYTES, REPORT_TOO_LARGE);
        let report: Self =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .context("Reading the Linux triage report")?;
        report.validate_loaded()
    }

    pub(crate) fn validate_loaded(mut self) -> Result<Self> {
        self.validate_storage()?;
        self.findings = findings::summarize(&self.collection);
        Ok(self)
    }

    pub(crate) fn validate_storage(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported Linux triage report version");
        let limit = StreamLimit::from_bytes(self.target.max_bytes_per_stream)
            .context("Unsupported Linux triage stream size")?;
        let valid_output = |output: &Output| {
            if let Some(encoded) = &output.base64 {
                // Check the original bytes as well as their lossy rendering.
                Output::decode(encoded, limit).is_ok_and(|decoded| decoded.text == output.text)
            } else {
                // Historical v1 reports allowed 3x the 16 KiB limit for
                // lossy text, even when the original bytes were absent.
                let max_text = match limit {
                    StreamLimit::Kib16 => limit.bytes() * 3,
                    _ => limit.bytes(),
                };
                output.text.len() <= max_text
            }
        };
        ensure!(
            self.collection.samples.len() == PROBES.len()
                && self
                    .collection
                    .samples
                    .iter()
                    .zip(&self.target.probes)
                    .zip(PROBES)
                    .all(|((sample, probe), (id, _, _))| sample.id == id
                        && probe.id == id
                        && probe.command.len() <= 256
                        && probe.sampling.len() <= 512
                        && probe.fallback_source.as_deref() == probe.fallback_source()
                        && sample.valid_fallback()
                        && (sample.fallback_source.is_none()
                            || sample.fallback_source == probe.fallback_source)
                        && valid_output(&sample.stdout)
                        && valid_output(&sample.stderr))
                && [
                    &self.target.host,
                    &self.target.user,
                    &self.target.host_key_fingerprint
                ]
                .iter()
                .all(|text| text.len() <= 4096),
            "The Linux triage report has invalid sample metadata or output"
        );
        Ok(())
    }

    pub(crate) fn check_destination(path: &Path) -> Result<&Path> {
        diagnostic_destination(path, "triage report")
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write as _;

        let directory = Self::check_destination(path)?;
        self.validate_storage()?;
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut output = crate::transcript::BoundedWriter::new(
                staged.as_file_mut(),
                REPORT_BYTES,
                REPORT_TOO_LARGE,
            );
            serde_json::to_writer_pretty(&mut output, self)?;
            output.flush()?;
        }
        staged.as_file().sync_all()?;
        staged
            .persist_noclobber(path)
            .map_err(|error| error.error)
            .context("Saving the Linux triage report")?;
        Ok(())
    }
}

pub(crate) fn diagnostic_destination<'a>(path: &'a Path, artifact: &str) -> Result<&'a Path> {
    ensure!(
        path.is_absolute() && path.file_name().is_some(),
        "Choose an absolute path for a new {artifact}"
    );
    let parent = path
        .parent()
        .with_context(|| format!("The {artifact} has no parent directory"))?;
    ensure!(parent.is_dir(), "The {artifact} directory does not exist");
    ensure!(
        !path.try_exists()?,
        "The {artifact} destination already exists"
    );
    Ok(parent)
}

fn command(limit: StreamLimit) -> String {
    format!(
        "/bin/sh -c {} w11term-triage {} {}",
        quote(SUPERVISOR),
        quote(WORKER),
        limit.kib()
    )
}

pub(super) async fn read_diagnostic(
    link: &ConnectionShare,
    operation: &str,
    command: String,
    stdout_limit: usize,
    stdout: &mut impl DiagnosticStdout,
    stop: Option<&CaptureStop>,
) -> Result<Vec<u8>> {
    read_diagnostic_streams(link, operation, command, stdout_limit, stdout, stop, false).await
}

pub(super) struct DiagnosticCommand {
    command: String,
    stdin: Option<String>,
}

impl DiagnosticCommand {
    pub(super) fn with_input(command: String, stdin: String) -> Self {
        Self {
            command,
            stdin: Some(stdin),
        }
    }
}

impl From<String> for DiagnosticCommand {
    fn from(command: String) -> Self {
        Self {
            command,
            stdin: None,
        }
    }
}

pub(super) async fn read_diagnostic_streams(
    link: &ConnectionShare,
    operation: &str,
    command: impl Into<DiagnosticCommand>,
    stdout_limit: usize,
    stdout: &mut impl DiagnosticStdout,
    stop: Option<&CaptureStop>,
    combined: bool,
) -> Result<Vec<u8>> {
    let mut guard = link
        .open_session()
        .await
        .with_context(|| format!("Opening SSH channel for {operation}"))?;
    let channel = guard.channel();
    let command = command.into();
    channel.exec(true, command.command).await?;
    if let Some(input) = command.stdin {
        channel.data(input.as_bytes()).await?;
    }
    let mut received = 0;
    let mut logs = combined.then(|| log_streams::LogStreams::new(operation, stdout_limit));
    let mut stderr = Vec::new();
    let mut result = None;
    let mut eof = false;
    let mut stop = stop.map(CaptureStop::subscribe);
    loop {
        let message = tokio::select! {
            biased;
            message = channel.wait() => message,
            _ = async {
                if let Some(stop) = &mut stop {
                    let _ = stop.wait_for(|requested| *requested).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                stop = None;
                // A completed report can still arrive if the request races channel closure.
                let _ = channel.data(b"stop\n".as_slice()).await;
                continue;
            }
        };
        let Some(message) = message else { break };
        match message {
            ChannelMsg::Data { data } => {
                if let Some(logs) = &mut logs {
                    logs.write(log_streams::Stream::Stdout, &data, stdout)
                        .await?;
                } else {
                    received += data.len();
                    ensure!(
                        received <= stdout_limit,
                        "Remote {operation} output exceeds its byte limit"
                    );
                    stdout.write(&data).await?;
                }
            }
            ChannelMsg::ExtendedData { data, .. } => {
                if let Some(logs) = &mut logs {
                    // Keep the failed-exit diagnostic independent of the merged log.
                    stderr.extend_from_slice(&data[..data.len().min(STREAM_BYTES - stderr.len())]);
                    logs.write(log_streams::Stream::Stderr, &data, stdout)
                        .await?;
                } else {
                    ensure!(
                        stderr.len() + data.len() <= STREAM_BYTES,
                        "Remote {operation} diagnostic messages exceed their byte limit"
                    );
                    stderr.extend_from_slice(&data);
                }
            }
            ChannelMsg::Failure => {
                bail!("The server rejected the SSH exec request for {operation}")
            }
            ChannelMsg::Eof => eof = true,
            ChannelMsg::ExitStatus { exit_status } => result = Some(exit_status),
            ChannelMsg::Close => break,
            _ => (),
        }
        if eof && result.is_some() {
            break;
        }
    }
    if result != Some(0) {
        bail!(RemoteDiagnosticExit {
            operation: operation.into(),
            status: result,
            diagnostic: crate::events::display_field(&String::from_utf8_lossy(&stderr)),
        });
    }
    if let Some(logs) = logs {
        logs.finish(stdout).await?;
    }
    Ok(stderr)
}

#[derive(Debug)]
pub(super) struct RemoteDiagnosticExit {
    operation: String,
    pub(super) status: Option<u32>,
    pub(super) diagnostic: String,
}

impl std::fmt::Display for RemoteDiagnosticExit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Remote {} failed ({:?}): {}",
            self.operation, self.status, self.diagnostic
        )
    }
}

impl std::error::Error for RemoteDiagnosticExit {}

struct ArtifactMessages {
    operation: &'static str,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    status: Option<u32>,
}

impl ArtifactMessages {
    fn new(operation: &'static str) -> Self {
        Self {
            operation,
            stdout: Vec::new(),
            stderr: Vec::new(),
            status: None,
        }
    }

    async fn receive(&mut self, channel: &mut Channel<client::Msg>) -> Result<bool> {
        match channel.wait().await {
            Some(ChannelMsg::Data { data }) => {
                ensure!(
                    self.stdout.len() + data.len() <= 4096,
                    "{} metadata exceeds its limit",
                    self.operation
                );
                self.stdout.extend_from_slice(&data);
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                ensure!(
                    self.stderr.len() + data.len() <= 12 * 1024,
                    "{} diagnostics exceed their limit",
                    self.operation
                );
                self.stderr.extend_from_slice(&data);
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => self.status = Some(exit_status),
            Some(ChannelMsg::Failure) => {
                bail!("The server rejected the {} command", self.operation)
            }
            Some(ChannelMsg::Close) | None => return Ok(false),
            _ => (),
        }
        Ok(true)
    }

    async fn line(&mut self, channel: &mut Channel<client::Msg>) -> Result<String> {
        loop {
            if let Some(i) = self.stdout.iter().position(|&byte| byte == b'\n') {
                let line = self.stdout.drain(..=i).collect::<Vec<_>>();
                return Ok(std::str::from_utf8(&line[..i])?.to_owned());
            }
            if !self.receive(channel).await? {
                bail!(
                    "{} ended early ({:?}). {}",
                    self.operation,
                    self.status,
                    crate::events::display_field(&String::from_utf8_lossy(&self.stderr))
                );
            }
        }
    }

    async fn finish(&mut self, channel: &mut Channel<client::Msg>) -> Result<()> {
        while self.status.is_none() && self.receive(channel).await? {}
        ensure!(
            self.status == Some(0) && self.stdout.is_empty(),
            "{} cleanup failed",
            self.operation
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Collection {
    pub started_unix_ms: u64,
    pub finished_unix_ms: u64,
    pub supervisor_status: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped_by_user: bool,
    pub samples: Vec<Sample>,
}

#[derive(Serialize, Deserialize)]
pub struct Sample {
    pub id: String,
    pub started_unix_ms: Option<u64>,
    pub finished_unix_ms: Option<u64>,
    pub exit_status: Option<u32>,
    pub status: SampleStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback_source: Option<String>,
    pub stdout: Output,
    pub stderr: Output,
}

impl Sample {
    // Failed or bounded collections can stop partway through a process name.
    // A complete capture may legitimately end without a trailing newline.
    fn complete_stdout(&self) -> &str {
        let text = self.stdout.text.as_str();
        if self.ended_early() && !text.ends_with('\n') {
            text.rsplit_once('\n').map_or("", |(complete, _)| complete)
        } else {
            text
        }
    }

    fn ended_early(&self) -> bool {
        self.stdout.at_byte_limit
            || matches!(
                self.status,
                SampleStatus::Incomplete
                    | SampleStatus::TimedOut
                    | SampleStatus::OutputLimit
                    | SampleStatus::Failed
            )
    }

    /// Only a missing program can have substitute output. Its original exit
    /// status and stderr are retained alongside the kernel readings.
    pub fn fallback_source(&self) -> Option<&'static str> {
        fallback_path(&self.id).filter(|&path| {
            self.fallback_source.as_deref() == Some(path)
                && self.status == SampleStatus::Missing
                && self.exit_status == Some(127)
                && self.started_unix_ms.is_some()
                && self.finished_unix_ms.is_some()
                && !self.stdout.text.is_empty()
        })
    }

    fn valid_fallback(&self) -> bool {
        self.fallback_source.is_none() || self.fallback_source().is_some()
    }

    fn complete_fallback(&self) -> Option<&str> {
        (!self.stdout.at_byte_limit && !self.stderr.at_byte_limit && self.stdout.base64.is_none())
            .then_some(self.stdout.text.as_str())
    }

    fn process_interval(&self) -> Option<intervals::process::Interval<'_>> {
        if self.fallback_source()? != "/proc/PID/stat" {
            return None;
        }
        intervals::process::parse(self.complete_fallback()?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SampleStatus {
    Ok,
    Missing,
    TimedOut,
    Incomplete,
    OutputLimit,
    PermissionDenied,
    Failed,
}

#[derive(Serialize, Deserialize)]
pub struct Output {
    pub text: String,
    pub at_byte_limit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    base64: Option<String>,
}

impl Output {
    fn decode(encoded: &str, limit: StreamLimit) -> Result<Self> {
        ensure!(
            encoded.len() <= limit.encoded_bytes(),
            "Triage sample exceeds its byte limit"
        );
        let bytes = STANDARD
            .decode(encoded)
            .context("Invalid base64 in remote triage sample")?;
        ensure!(
            bytes.len() <= limit.bytes(),
            "Triage sample exceeds its byte limit"
        );
        let at_byte_limit = bytes.len() == limit.bytes();
        let (text, base64) = match String::from_utf8(bytes) {
            Ok(text) => (text, None),
            Err(error) => (
                String::from_utf8_lossy(error.as_bytes()).into_owned(),
                Some(encoded.into()),
            ),
        };
        Ok(Self {
            text,
            at_byte_limit,
            base64,
        })
    }
}

fn number<T: std::str::FromStr>(field: &str) -> Result<Option<T>> {
    if field == "-" {
        return Ok(None);
    }
    field
        .parse()
        .map(Some)
        .map_err(|_| anyhow::anyhow!("Invalid timestamp or status in remote triage sample"))
}

fn parse(bytes: &[u8], limit: StreamLimit) -> Result<Collection> {
    let mut lines = std::str::from_utf8(bytes)
        .context("Invalid remote triage framing")?
        .lines();
    let header = lines
        .next()
        .context("Remote triage did not return a report")?;
    let (version, start, end, status, stopped_by_user) =
        match header.split('\t').collect::<Vec<_>>()[..] {
            [version, start, end, status] => (version, start, end, status, false),
            [version, start, end, status, "stopped"] => (version, start, end, status, true),
            _ => bail!("Invalid remote triage report header"),
        };
    ensure!(
        version == "w11term-linux-triage-v1",
        "Unrecognized remote triage protocol"
    );
    let supervisor_status = status.parse()?;
    ensure!(
        !stopped_by_user || supervisor_status != 0,
        "Invalid stopped triage status"
    );
    let mut samples = Vec::with_capacity(PROBES.len());
    for (id, _, _) in PROBES {
        let line = lines.next().context("Remote triage report is incomplete")?;
        let fields = line.splitn(8, '\t').collect::<Vec<_>>();
        let [seen, start, end, code, out, err, ref extra @ ..] = fields[..] else {
            bail!("Invalid remote triage sample");
        };
        ensure!(seen == id, "Unexpected remote triage sample {seen}");
        let fallback_source = match extra {
            [] => None,
            [source] if Some(*source) == fallback_path(id) => Some((*source).to_owned()),
            _ => bail!("Invalid fallback source for {id}"),
        };
        let stdout = Output::decode(out, limit)?;
        let stderr = Output::decode(err, limit)?;
        let exit_status = number(code)?;
        let status = match exit_status {
            Some(0) => SampleStatus::Ok,
            Some(127) => SampleStatus::Missing,
            None if !stopped_by_user && matches!(supervisor_status, 124 | 137) => {
                SampleStatus::TimedOut
            }
            None => SampleStatus::Incomplete,
            Some(_) if stdout.at_byte_limit || stderr.at_byte_limit => SampleStatus::OutputLimit,
            Some(_) => {
                let message = stderr.text.to_ascii_lowercase();
                if message.contains("operation not permitted")
                    || message.contains("permission denied")
                {
                    SampleStatus::PermissionDenied
                } else {
                    SampleStatus::Failed
                }
            }
        };
        let sample = Sample {
            id: id.into(),
            started_unix_ms: number(start)?,
            finished_unix_ms: number(end)?,
            exit_status,
            status,
            fallback_source,
            stdout,
            stderr,
        };
        ensure!(
            sample.valid_fallback(),
            "Invalid fallback measurement for {id}"
        );
        samples.push(sample);
    }
    ensure!(
        lines.next() == Some("end") && lines.next().is_none(),
        "Remote triage report is incomplete or has trailing data"
    );
    Ok(Collection {
        started_unix_ms: start.parse()?,
        finished_unix_ms: end.parse()?,
        supervisor_status,
        stopped_by_user,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_fixture(limit: StreamLimit) -> Report {
        let mut wire = String::from("w11term-linux-triage-v1\t10\t20\t0\n");
        for (id, _, _) in PROBES {
            wire.push_str(&format!("{id}\t10\t20\t0\t\t\n"));
        }
        wire.push_str("end\n");
        Report {
            version: 1,
            target: Plan {
                connection_generation: 1,
                host: "host".into(),
                user: "user".into(),
                port: 22,
                host_key_fingerprint: "SHA256:fixture".into(),
                deadline_seconds: 60,
                max_bytes_per_stream: limit.bytes(),
                probes: PROBES.map(|(id, command, _)| Probe {
                    id: id.into(),
                    command: command.into(),
                    sampling: "untrusted".into(),
                    fallback_source: None,
                }),
            },
            collection: parse(wire.as_bytes(), limit).unwrap(),
            findings: Vec::new(),
        }
    }

    #[test]
    fn peer_review_keeps_only_typed_readings_and_preserves_host_slots() {
        use crate::triage_comparison::hosts::{Column, markdown};
        let mut report = report_fixture(StreamLimit::Kib16);
        assert!(markdown(&[Column::Report(&report), Column::Failed]).is_none());
        report.target.host = "internal-only".into();
        for sample in &mut report.collection.samples {
            let text = match sample.id.as_str() {
                "iostat" => "Device %util await\nprivate-volume 40 12.34\n",
                "sar-dev" => "01:00:00 IFACE rxkB/s txkB/s\n01:00:01 private-nic 10 2\n",
                "free" => {
                    sample.status = SampleStatus::OutputLimit;
                    "total available\nMem: 1024 32\nSwap: 0"
                }
                _ => "raw-secret\n",
            };
            sample.stdout.text = text.into();
        }
        let report = report.validate_loaded().unwrap();
        let table =
            markdown(&[Column::Failed, Column::Report(&report), Column::Unavailable]).unwrap();
        assert!(table.contains("| Metric | Host 1 | Host 2 | Host 3 |"));
        assert!(table.contains(
            "| Coverage | Collection failed | 9 of 10 checks complete | Report unavailable |"
        ));
        assert!(table.contains("| Peak average I/O latency | — | 12.34 ms | — |"));
        assert!(table.contains("| Peak interface traffic | — | 12.0 KiB/s RX + TX | — |"));
        assert!(table.contains("| Available memory | — | 32 of 1024 MiB · Partial | — |"));
        for excluded in [
            "internal-only",
            "SHA256",
            "private-",
            "raw-secret",
            "01:00:01",
            "Mem:",
        ] {
            assert!(!table.contains(excluded));
        }
    }

    #[test]
    fn triage_journals_require_the_same_account_server_and_host_key() {
        let target = report_fixture(StreamLimit::Kib16).target;
        let key = "SHA256:fixture";
        assert!(target.matches_endpoint("HOST", "user", 22, key));
        assert!(!target.matches_endpoint("other", "user", 22, key));
        assert!(!target.matches_endpoint("host", "User", 22, key));
        assert!(!target.matches_endpoint("host", "user", 2222, key));
        assert!(!target.matches_endpoint("host", "user", 22, "SHA256:other"));
    }

    fn paired_wire() -> String {
        let mut wire = String::from("w11term-linux-triage-v1\t1000\t3000\t0\n");
        for (id, _, _) in PROBES {
            if id == "mpstat" {
                let out = STANDARD.encode(concat!(
                    "cpu 1 0 0 1 0 0 0 0 0 0\ncpu0 1 0 0 1 0 0 0 0 0 0\n",
                    "cpu 4 0 0 2 0 0 0 0 0 0\ncpu0 4 0 0 2 0 0 0 0 0 0\n"
                ));
                let err = STANDARD.encode("mpstat: command not found\n");
                wire.push_str(&format!(
                    "{id}\t1000\t3000\t127\t{out}\t{err}\t/proc/stat\n"
                ));
            } else {
                wire.push_str(&format!("{id}\t1000\t3000\t0\t\t\n"));
            }
        }
        wire.push_str("end\n");
        wire
    }

    fn paired_report() -> Report {
        let mut report = report_fixture(StreamLimit::Kib16);
        report.target.probes[3].fallback_source = Some("/proc/stat".into());
        report.collection = parse(paired_wire().as_bytes(), StreamLimit::Kib16).unwrap();
        report.validate_loaded().unwrap()
    }

    #[test]
    fn single_finding_timeline_tracks_the_peak_device_across_gaps() {
        use crate::triage_comparison::{FindingTimeline, Intervals};
        let mut report = report_fixture(StreamLimit::Kib16);
        let disk = &mut report.collection.samples[5];
        disk.stdout.text =
            "Device %util\nsda 0\nsdb 75\n\nDevice %util\nsdb 60\n\nDevice %util\nsda 80\n".into();
        disk.status = SampleStatus::OutputLimit;
        let report = std::sync::Arc::new(report.validate_loaded().unwrap());
        let index = report
            .findings
            .iter()
            .position(|f| f.metric() == Some(Metric::DeviceBusy))
            .unwrap();
        assert!(FindingTimeline::new(&report, 2, index).is_none());
        let timeline = FindingTimeline::new(&report, 5, index).unwrap();
        let series = timeline.series().unwrap();
        assert_eq!(series.reported(), 3);
        assert_eq!(series.value_at(1), Some((0.0, 2)));
        assert_eq!(series.value_at(2), None);
        assert_eq!(series.value_at(3), Some((80.0, 9)));
        assert!(
            series
                .coverage_label("iostat")
                .contains("sda · 2 of 3 intervals · Mean 40.0% · Incomplete probe")
        );
        let Intervals::Metric(series) = series else {
            panic!()
        };
        assert_eq!(series.observations[1].text, "sda 80");
        assert!(series.observations[1].peak);
        let other = timeline.series_for_line(6).unwrap();
        assert_eq!(other.value_at(1), Some((75.0, 3)));
        assert_eq!(other.value_at(2), Some((60.0, 6)));
        assert_eq!(other.value_at(3), None);
        assert_eq!(timeline.resource_peaks()[1].stdout_line, 3);
        let rows = timeline.resources_at(1, Some(2));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].resource, rows[0].value, rows[0].baseline),
            (1, 75.0, Some(60.0))
        );
        assert_eq!(rows[0].change.unwrap().to_string(), "+15.0 pp");
        assert_eq!(
            (rows[1].resource, rows[1].value, rows[1].baseline),
            (0, 0.0, None)
        );
        assert!(rows[1].change.is_none());
        let sparse = timeline.resources_at(2, Some(3));
        let text = timeline
            .resource_text(
                crate::triage_comparison::ResourceTable::Interval {
                    number: 1,
                    pinned: Some(2),
                    rows: &rows,
                },
                &[0, 1],
            )
            .unwrap();
        assert!(text.starts_with("iostat · device busy time · Pinned interval 2 · Current interval 1 · 2 of 2 observed resources · Incomplete probe"));
        assert!(text.contains("| sdb | 60.0% | 75.0% | +15.0 pp | 6 | 3 |"));
        assert!(text.contains("| sda | — | 0.0% | — | — | 2 |"));
        assert_eq!(sparse.len(), 1);
        assert_eq!(sparse[0].stdout_line, 6);
        assert!(sparse[0].baseline.is_none());
        assert!(timeline.resources_at(0, None).is_empty());
        assert!(timeline.resources_at(4, None).is_empty());
    }

    #[test]
    fn triage_resource_peaks_follow_each_cpu_and_ignore_averages_and_duplicates() {
        use crate::triage_comparison::{FindingTimeline, Intervals};
        let mut report = report_fixture(StreamLimit::Kib16);
        report.collection.samples[3].stdout.text = concat!(
            "12:00:00 CPU %idle %iowait %steal\n",
            "12:00:01 all 0 0 0\n",
            "12:00:01 010 20 0 0\n",
            "12:00:01 2 40 0 0\n",
            "12:00:01 2 20 0 0\n",
            "12:00:01 3 100 0 0\n",
            "12:00:01 4 98 99 0\n",
            "12:00:02 10 20 0 0\n",
            "12:00:02 2 30 0 0\n",
            "12:00:02 0 5 0 0\n",
            "Average: 3 0 0 0\n"
        )
        .into();
        let report = std::sync::Arc::new(report.validate_loaded().unwrap());
        let index = report
            .findings
            .iter()
            .position(|f| f.metric() == Some(Metric::LogicalCpuBusy))
            .unwrap();
        let timeline = FindingTimeline::new(&report, 3, index).unwrap();
        let peaks = timeline.resource_peaks();
        assert_eq!(
            peaks
                .iter()
                .map(|r| (
                    r.name.as_str(),
                    r.value,
                    r.interval,
                    r.stdout_line,
                    r.observed
                ))
                .collect::<Vec<_>>(),
            [
                ("0", 95.0, 2, 10, 1),
                ("2", 80.0, 1, 5, 2),
                ("10", 80.0, 2, 8, 2),
                ("3", 0.0, 1, 6, 1)
            ]
        );
        for rejected in [0, 1, 2, 4, 7, 11, usize::MAX] {
            assert!(timeline.series_for_line(rejected).is_none());
        }
        let Intervals::Metric(series) = timeline.series_for_line(9).unwrap() else {
            panic!()
        };
        assert_eq!(series.subject.as_deref(), Some("2"));
        assert_eq!(series.observations.len(), 2);
        assert_eq!(series.observations[0].stdout_line, 5);
        assert!(series.observations[0].peak);
        assert!(!series.observations[1].peak);
        assert_eq!(timeline.series().unwrap().value_at(2), Some((95.0, 10)));
        let readings = timeline.resources_at(2, Some(1));
        assert_eq!(
            readings.iter().map(|r| r.stdout_line).collect::<Vec<_>>(),
            [10, 8, 9]
        );
        assert!(readings[0].baseline.is_none());
        assert_eq!(readings[1].baseline, Some(80.0));
        assert!(readings[1].change.is_none());
        assert_eq!(readings[2].change.unwrap().to_string(), "-10.0 pp");
        use crate::triage_comparison::ResourceTable;
        let peaks = timeline
            .resource_text(ResourceTable::Peaks, &[2, 1])
            .unwrap();
        assert!(peaks.starts_with("mpstat · Peak busy time · 2 of 4 resources"));
        assert!(
            peaks.ends_with("| 10 | 80.0% | 2 | 2 of 2 | 8 |\r\n| 2 | 80.0% | 1 | 2 of 2 | 5 |")
        );
        assert!(!peaks.contains("12:00:"));
        assert!(timeline.resource_text(ResourceTable::Peaks, &[]).is_none());
        // A Markdown table can fit on the clipboard while its citation
        // index pushes the review over the hard input limit.
        let many = vec![1; 20_000];
        assert!(
            timeline
                .resource_text(ResourceTable::Peaks, &many)
                .is_some()
        );
        assert!(
            timeline
                .resource_review(ResourceTable::Peaks, &many)
                .is_none()
        );
        assert!(
            timeline
                .resource_text(ResourceTable::Peaks, &[0, 4])
                .is_none()
        );
        let unchanged = timeline
            .resource_text(
                ResourceTable::Interval {
                    number: 2,
                    pinned: Some(1),
                    rows: &readings,
                },
                &[1],
            )
            .unwrap();
        assert!(unchanged.contains("| 10 | 80.0% | 80.0% | 0 | 3 | 8 |"));
    }

    #[test]
    fn triage_single_interval_ranks_total_traffic_and_includes_zeroes() {
        use crate::triage_comparison::FindingTimeline;
        let mut report = report_fixture(StreamLimit::Kib16);
        report.collection.samples[7].stdout.text = concat!(
            "00:00:00 IFACE rxkB/s txkB/s\n",
            "00:00:01 eth0 30 0\n",
            "00:00:01 tap0 1 38\n",
            "00:00:01 eth1 0 0\n"
        )
        .into();
        let report = std::sync::Arc::new(report.validate_loaded().unwrap());
        let index = report
            .findings
            .iter()
            .position(|f| f.metric() == Some(Metric::InterfaceTraffic))
            .unwrap();
        let timeline = FindingTimeline::new(&report, 7, index).unwrap();
        let peaks = timeline.resource_peaks();
        assert_eq!(peaks.len(), 3);
        assert_eq!((peaks[0].name.as_str(), peaks[0].value), ("tap0", 39.0));
        assert_eq!(
            timeline.series_for_line(4).unwrap().value_at(1),
            Some((0.0, 4))
        );
        let text = timeline
            .resource_text(
                crate::triage_comparison::ResourceTable::Interval {
                    number: 1,
                    pinned: None,
                    rows: &timeline.resources_at(1, None),
                },
                &[0, 2],
            )
            .unwrap();
        assert!(text.contains("| Interface | Current | Peak | Peak interval | Line |"));
        assert!(text.ends_with("| tap0 | 39.00 KiB/s | 39.00 KiB/s | 1 | 3 |\r\n| eth1 | 0.00 KiB/s | 0.00 KiB/s | 1 | 4 |"));
    }

    #[test]
    fn a_report_chart_omits_the_boot_average_and_never_charts_a_single_sample() {
        use crate::triage_comparison::FindingTimeline;
        for (tail, chart) in [("", false), ("1 0 35 10 55\n", true)] {
            let mut report = report_fixture(StreamLimit::Kib16);
            report.collection.samples[2].stdout.text =
                format!("r b us sy id\n1 0 90 10 0\n1 0 10 10 80\n{tail}");
            let report = std::sync::Arc::new(report.validate_loaded().unwrap());
            let index = report
                .findings
                .iter()
                .position(|f| f.metric() == Some(Metric::CpuBusy))
                .unwrap();
            let timeline = FindingTimeline::new(&report, 2, index);
            assert_eq!(timeline.is_some(), chart);
            if let Some(timeline) = timeline {
                let series = timeline.series().unwrap();
                assert_eq!(series.value_at(1), Some((20.0, 3)));
                assert_eq!(series.value_at(2), Some((45.0, 4)));
                assert!(
                    series
                        .readings(false)
                        .nth(1)
                        .unwrap()
                        .label
                        .contains("Peak")
                );
            }
        }
    }

    #[test]
    fn proc_interface_evidence_survives_reload_without_becoming_a_sar_rate() {
        use crate::triage_comparison::{Comparison, check_complete};
        const HEADER: &str = concat!(
            "Inter-| Receive | Transmit\n",
            " face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n"
        );
        let row = |name: &str, rx: u64, tx: u64| {
            format!(" {name}: {rx} 1 0 0 0 0 0 0 {tx} 1 0 0 0 0 0 0\n")
        };
        let raw = format!(
            "{HEADER}{}{}{HEADER}{}{}",
            row("private0", 20, 10),
            row("lan1", 1000, 2000),
            row("lan1", 1001, 2000),
            row("private0", 27, 21)
        );
        let wire = paired_wire().replace(
            "sar-dev\t1000\t3000\t0\t\t\n",
            &format!(
                "sar-dev\t1000\t3000\t127\t{}\t{}\t/proc/net/dev\n",
                STANDARD.encode(raw),
                STANDARD.encode("sar unavailable\n")
            ),
        );
        let mut report = paired_report();
        report.target.probes[7].fallback_source = Some("/proc/net/dev".into());
        report.collection = parse(wire.as_bytes(), StreamLimit::Kib16).unwrap();
        let report = std::sync::Arc::new(
            serde_json::from_slice::<Report>(&serde_json::to_vec(&report).unwrap())
                .unwrap()
                .validate_loaded()
                .unwrap(),
        );
        assert!(!check_complete(&report, 7));
        let finding = report
            .findings
            .iter()
            .find(|f| f.label == "/proc/net/dev fallback")
            .unwrap();
        assert_eq!(finding.peak_traffic_interface(), Some("private0"));
        assert_eq!(finding.evidence_lines().collect::<Vec<_>>(), [3, 8]);
        assert_eq!(finding.evidence_pairs(), [[3, 8]]);
        assert_eq!(finding.evidence_anchor(), Some(8));
        assert!(finding.measurement(Metric::InterfaceTraffic).is_none());
        // A summary lists changes only. Compare with the earlier report
        // which had no /proc/net/dev observation.
        let comparison =
            Comparison::new([report, std::sync::Arc::new(paired_report())], [None, None]);
        let change = comparison
            .changes()
            .iter()
            .find(|c| comparison.title(c) == "/proc/net/dev fallback")
            .unwrap();
        let anonymous = comparison.change_measurement(change);
        assert!(anonymous.contains("RX 7 B") && anonymous.contains("TX 11 B"));
        assert!(!anonymous.contains("private0") && !anonymous.contains("KiB/s"));
        let (number, text) = comparison.observation_line(change, 0).unwrap();
        assert_eq!(number, 8);
        assert!(text.contains("private0: 27"));
        let rows = comparison.observation_pairs(change, 0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].first.stdout_line, 3);
        assert_eq!(rows[0].second.text, text);
        assert!(comparison.observation_pairs(change, 1).is_empty());
    }

    #[test]
    fn missing_sysstat_follow_ups_keep_measurements_but_withhold_local_identities() {
        use crate::triage_comparison::{Comparison, check_complete};
        use std::sync::Arc;

        let capture = |name: &str, pid: u32, cpu: u32, ticks: u32, sectors: u32| {
            let mut report = paired_report();
            let samples = &mut report.collection.samples;
            samples[3].stdout.text = samples[3]
                .stdout
                .text
                .replace("cpu0 ", &format!("cpu{cpu} "));
            for (index, text) in [
                (
                    4,
                    format!(
                        "proc-cpu-v1\t100\t310.00\t312.00\t42\n{pid}\t2000\t0\t0\t{ticks}\t0\t{name} (PID 999)\n"
                    ),
                ),
                (
                    5,
                    format!(
                        "8 0 {name} 10 2 40 4 20 6 80 8 3 10 11\n8 0 {name} 12 3 {sectors} 5 21 8 88 9 0 11 12\n"
                    ),
                ),
            ] {
                let sample = &mut samples[index];
                let source = fallback_path(&sample.id).unwrap();
                report.target.probes[index].fallback_source = Some(source.into());
                sample.fallback_source = Some(source.into());
                sample.status = SampleStatus::Missing;
                sample.exit_status = Some(127);
                sample.stderr.text = format!("{}: command not found\n", sample.id);
                sample.stdout.text = text;
            }
            let local = report.validate_loaded().unwrap();
            let saved = serde_json::to_vec(&local).unwrap();
            Arc::new(
                serde_json::from_slice::<Report>(&saved)
                    .unwrap()
                    .validate_loaded()
                    .unwrap(),
            )
        };
        let before = capture("private-before", 98762, 71, 250, 112);
        let after = capture("private-after", 87651, 83, 50, 52);
        let comparison = Comparison::new([before, after], [None, None]);
        for (label, local, expected) in [
            (
                "/proc/PID/stat fallback",
                "private-before (PID 999) (PID 98762)",
                ["125.0% CPU", "25.0% CPU"],
            ),
            (
                "/proc/diskstats fallback",
                "private-before",
                ["Read sectors 72", "Read sectors 12"],
            ),
            (
                "/proc/stat fallback",
                "Busiest CPU 71",
                ["CPU busy 75.0%", "Busiest CPU at 75.0%"],
            ),
        ] {
            let change = comparison
                .changes()
                .iter()
                .find(|c| comparison.title(c) == label)
                .unwrap();
            assert!(comparison.value(change, 0).contains(local));
            assert!(change.delta.is_none());
            assert!(
                comparison
                    .reports()
                    .iter()
                    .all(|report| !check_complete(report, change.probe))
            );
            let attached = comparison.change_measurement(change);
            assert!(attached.contains("Utility missing") && attached.contains("Exit 127"));
            for metric in expected {
                assert!(attached.contains(metric), "{label} is missing {metric}");
            }
            // A failing privacy check must not print the evidence it rejected.
            for (index, private) in [
                "private-",
                "98762",
                "87651",
                "PID 999",
                "CPU 71",
                "CPU 83",
                "stdout lines",
                "command not found",
            ]
            .into_iter()
            .enumerate()
            {
                assert!(
                    !attached.contains(private),
                    "{label} failed privacy check {index}"
                );
            }
        }
    }

    #[test]
    fn paired_report_preserves_missing_tool_and_recomputes_the_observation() {
        use crate::triage_comparison::{check_complete, check_status, coverage_summary};

        let legacy = serde_json::to_vec(&report_fixture(StreamLimit::Kib16)).unwrap();
        assert!(
            !std::str::from_utf8(&legacy)
                .unwrap()
                .contains("fallback_source")
        );
        serde_json::from_slice::<Report>(&legacy)
            .unwrap()
            .validate_loaded()
            .unwrap();

        let encoded = serde_json::to_vec(&paired_report()).unwrap();
        let report = serde_json::from_slice::<Report>(&encoded)
            .unwrap()
            .validate_loaded()
            .unwrap();
        let sample = &report.collection.samples[3];
        assert_eq!(sample.fallback_source(), Some("/proc/stat"));
        assert_eq!(sample.stderr.text, "mpstat: command not found\n");
        assert!(!check_complete(&report, 3));
        assert_eq!(
            coverage_summary(&report),
            "9 of 10 checks complete · 1 with /proc data"
        );
        assert_eq!(
            check_status(&report, 3),
            "Utility missing · /proc/stat fallback · Exit 127"
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.label == "mpstat coverage" && f.value == "Utility missing")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.label == "/proc/stat fallback" && f.value.contains("CPU busy 75.0%"))
        );
        assert_eq!(
            Report::recheck_label(&report.recheck_command(3).unwrap()),
            Some(PROBES[3].1)
        );
    }

    #[test]
    fn process_counters_reopen_with_evidence_but_cannot_supply_pidstat_rows() {
        let text =
            "proc-cpu-v1\t100\t310.00\t312.00\t42\n77\t2000\t80\t10\t300\t40\trender worker\n";
        let wire = paired_wire().replace(
            "pidstat\t1000\t3000\t0\t\t\n",
            &format!(
                "pidstat\t1000\t3000\t127\t{}\t{}\t/proc/PID/stat\n",
                STANDARD.encode(text),
                STANDARD.encode("pidstat: command not found\n")
            ),
        );
        let mut report = paired_report();
        report.target.probes[4].fallback_source = Some("/proc/PID/stat".into());
        report.collection = parse(wire.as_bytes(), StreamLimit::Kib16).unwrap();
        let mut saved = serde_json::from_slice::<Report>(&serde_json::to_vec(&report).unwrap())
            .unwrap()
            .validate_loaded()
            .unwrap();
        let finding = saved
            .findings
            .iter()
            .find(|f| f.label == "/proc/PID/stat fallback")
            .unwrap();
        assert_eq!(finding.stdout_line, Some(2));
        assert!(
            finding
                .value
                .contains("render worker (PID 77) · 125.0% CPU")
        );
        assert!(finding.value.contains("42 matched over 2.00 s"));
        assert!(!crate::triage_comparison::check_complete(&saved, 4));
        assert_eq!(
            saved.process_interval().unwrap().processes[0].start_ticks,
            2000
        );
        saved.collection.samples[4].stdout.at_byte_limit = true;
        assert!(saved.process_interval().is_none());
        saved.collection.samples[4].stdout.at_byte_limit = false;
        saved.collection.samples[4].stdout.text =
            "08:59:58 UID PID %CPU Command\n08:59:59 0 77 160.0 worker\n".into();
        assert!(saved.process_interval().is_none());
        assert_eq!(saved.pidstat_rows().count(), 0);
        saved.collection.samples[4].stdout.text = "proc-cpu-v1\t100\t310.00\t312.00\t42\n".into();
        let idle = saved.validate_loaded().unwrap();
        assert!(idle.findings.iter().any(|f| f.stdout_line == Some(1)
            && f.value == "No CPU ticks recorded · 42 matched over 2.00 s"));
    }

    #[test]
    fn snapshots_reopen_with_evidence_but_never_count_as_successful_tools() {
        use crate::triage_comparison::check_complete;
        for (index, output, line, expected) in [
            (0, "1.25 0.75 0.50 2/120 188\n", 1, "1.25, 0.75, 0.50"),
            (
                6,
                "MemTotal: 65536 kB\nMemAvailable: 49152 kB\n",
                2,
                "48.0 MiB available",
            ),
        ] {
            let id = PROBES[index].0;
            let path = fallback_path(id).unwrap();
            let wire = paired_wire().replace(
                &format!("{id}\t1000\t3000\t0\t\t\n"),
                &format!(
                    "{id}\t1000\t3000\t127\t{}\t{}\t{path}\n",
                    STANDARD.encode(output),
                    STANDARD.encode("missing\n")
                ),
            );
            let mut report = paired_report();
            report.collection = parse(wire.as_bytes(), StreamLimit::Kib16).unwrap();
            assert!(report.validate_storage().is_err());
            report.target.probes[index].fallback_source = Some(path.into());
            let reopened = serde_json::from_slice::<Report>(&serde_json::to_vec(&report).unwrap())
                .unwrap()
                .validate_loaded()
                .unwrap();
            let sample = &reopened.collection.samples[index];
            assert_eq!(sample.fallback_source(), Some(path));
            assert_eq!(sample.stderr.text, "missing\n");
            assert!(!check_complete(&reopened, index));
            assert!(reopened.findings.iter().any(|f| f.sample_id == id
                && f.stdout_line == Some(line)
                && f.value.contains(expected)));
            assert!(
                parse(
                    wire.replace(path, "/proc/stat").as_bytes(),
                    StreamLimit::Kib16
                )
                .is_err()
            );
        }
    }

    #[test]
    fn paired_sources_are_bound_to_the_reviewed_probe_and_exit_status() {
        for (before, after) in [
            ("/proc/stat", "/proc/diskstats"),
            ("/proc/stat", "/proc/stat\textra"),
            ("\t127\t", "\t0\t"),
            ("\t127\t", "\t126\t"),
            ("\t3000\t127\t", "\t-\t127\t"),
            (
                "free\t1000\t3000\t0\t\t\n",
                "free\t1000\t3000\t127\tYQ==\t\t/proc/stat\n",
            ),
        ] {
            let wire = paired_wire().replace(before, after);
            assert!(
                parse(wire.as_bytes(), StreamLimit::Kib16).is_err(),
                "{after}"
            );
        }
        let mut report = paired_report();
        report.target.probes[3].fallback_source = None;
        assert!(report.validate_storage().is_err());
        report.target.probes[3].fallback_source = Some("/proc/stat".into());
        report.collection.samples[3].status = SampleStatus::Ok;
        assert!(report.validate_storage().is_err());
        report.collection.samples[3].fallback_source = None;
        report.target.probes[3].fallback_source = Some("/other/file".into());
        assert!(report.validate_storage().is_err());
    }

    #[test]
    fn partial_or_unrecognized_pairs_never_supply_cpu_peaks() {
        let mut report = paired_report();
        for limited in [true, false] {
            let sample = &mut report.collection.samples[3];
            sample.stdout.at_byte_limit = limited;
            if !limited {
                sample.stdout.text =
                    "00:00:01 CPU %usr %iowait %steal %idle\n00:00:02 0 75 0 0 25\n".into();
            }
            assert!(!CpuRows::new(sample).has_cpu("0"));
            assert!(
                findings::summarize(&report.collection)
                    .iter()
                    .any(|f| f.label == "/proc/stat fallback"
                        && f.value == "No comparable counter pair")
            );
        }
    }

    #[test]
    fn report_locations_round_trip_search_hits_and_reject_missing_lines() {
        use crate::triage_search::{Location, search};
        use std::num::NonZeroUsize;

        let mut report = report_fixture(StreamLimit::Kib16);
        let sample = &mut report.collection.samples[4];
        sample.stdout.text = "header\r\n\r\nworker\n".into();
        sample.stderr.text = "worker warning".into();
        let hits: Vec<_> = search(&report, "worker").unwrap().collect();
        assert_eq!(hits.len(), 2);
        for hit in hits {
            let pos = Location::new("pidstat", Some(hit.stream()), NonZeroUsize::new(hit.line()))
                .unwrap();
            assert_eq!(pos.resolve(&report).unwrap(), hit.sample());
        }
        let stdout = |n| {
            Location::new("pidstat", None, NonZeroUsize::new(n))
                .unwrap()
                .resolve(&report)
        };
        assert_eq!(stdout(2).unwrap(), 4);
        assert!(stdout(4).is_err());
        assert!(stdout(usize::MAX).is_err());
        assert!(
            Location::new("pidstat", Some("stderr"), NonZeroUsize::new(2))
                .unwrap()
                .resolve(&report)
                .is_err()
        );
        assert_eq!(
            Location::new("top", None, None)
                .unwrap()
                .resolve(&report)
                .unwrap(),
            9
        );
        assert!(
            Location::new("top", None, NonZeroUsize::new(1))
                .unwrap()
                .resolve(&report)
                .is_err()
        );
    }

    #[test]
    fn full_triage_streams_round_trip_through_reports_and_comparisons() {
        use crate::triage_comparison::{Comparison, Filter};
        use std::sync::Arc;

        let directory = tempfile::tempdir().unwrap();
        let limits = [StreamLimit::Kib64, StreamLimit::Kib256];
        let reports = limits.map(|limit| {
            let mut report = report_fixture(limit);
            // A NUL escapes to six JSON bytes. One invalid byte also forces
            // storage of the full original stream as base64.
            let mut raw = vec![0; limit.bytes()];
            raw[0] = 0xff;
            let escaped = STANDARD.encode(&raw);
            let invalid = STANDARD.encode(vec![0xff; limit.bytes()]);
            for sample in &mut report.collection.samples {
                sample.stdout = Output::decode(&escaped, limit).unwrap();
                sample.stderr = Output::decode(&escaped, limit).unwrap();
                sample.status = SampleStatus::OutputLimit;
                sample.exit_status = Some(153);
            }
            report.collection.samples[0].stderr = Output::decode(&invalid, limit).unwrap();
            let path = directory.path().join(format!("{}.json", limit.kib()));
            report.save(&path).unwrap();
            assert!(path.metadata().unwrap().len() > 3 * 1024 * 1024);
            let loaded = Report::load(&path).unwrap();
            assert_eq!(loaded.collection.samples.len(), PROBES.len());
            for sample in &loaded.collection.samples {
                assert!(sample.stdout.base64.as_ref() == Some(&escaped));
                assert!(sample.stdout.at_byte_limit && sample.stderr.at_byte_limit);
            }
            assert!(loaded.collection.samples[0].stderr.base64.as_ref() == Some(&invalid));
            Arc::new(loaded)
        });
        let path = directory.path().join("comparison.json");
        Comparison::new(reports, [None, None])
            .write_bundle(&Filter::default(), File::create(&path).unwrap())
            .unwrap();
        assert!(path.metadata().unwrap().len() > 16 * 1024 * 1024);
        let (comparison, _) = Comparison::load_bundle(&path).unwrap();
        for (report, limit) in comparison.reports().iter().zip(limits) {
            assert_eq!(report.target.max_bytes_per_stream, limit.bytes());
            let sample = &report.collection.samples[0];
            assert_eq!(sample.stderr.text.len(), limit.bytes() * 3);
            assert!(sample.stderr.base64.is_some());
        }
    }

    #[test]
    fn triage_storage_checks_both_streams_and_preserves_legacy_text() {
        let mut legacy = report_fixture(StreamLimit::Kib16);
        legacy.collection.samples[0].stdout.text = "x".repeat(3 * 16384);
        assert!(legacy.validate_loaded().is_ok());

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.json");
        let limit = StreamLimit::Kib64;
        let mut report = report_fixture(limit);
        report.target.max_bytes_per_stream = usize::MAX;
        assert!(report.validate_storage().is_err());
        report.target.max_bytes_per_stream = limit.bytes();
        report.collection.samples[0].stderr.text = "x".repeat(limit.bytes() + 1);
        assert!(report.save(&path).is_err());
        assert!(!path.exists());
        serde_json::to_writer(File::create(&path).unwrap(), &report).unwrap();
        assert!(Report::load(&path).is_err());
        report.collection.samples[0].stderr.text.clear();
        report.collection.samples[0].stdout.base64 = Some(STANDARD.encode([0xff]));
        assert!(report.validate_storage().is_err());
        report.collection.samples[0].stdout.base64 = None;
        report.collection.samples.pop();
        assert!(report.validate_storage().is_err());
    }

    #[test]
    fn triage_rechecks_are_reviewable_and_use_only_the_matching_builtin() {
        let mut report = report_fixture(StreamLimit::default());
        for (index, (_, probe, _)) in PROBES.iter().enumerate() {
            let command = report.recheck_command(index).unwrap();
            reviewed::ReviewedCheck::validate(&command).unwrap();
            assert!(command.ends_with(&format!("bash -o pipefail -c '{probe}'")));
            assert_eq!(Report::recheck_label(&command), Some(*probe));
            assert!(Report::recheck_label(&format!("{command} extra")).is_none());
        }
        report.target.probes[0].command.push_str(" && other");
        report.target.probes[1].id = "uptime".into();
        report.collection.samples[2].id = "uptime".into();
        for index in [0, 1, 2, PROBES.len()] {
            assert!(report.recheck_command(index).is_none());
        }
    }

    #[test]
    fn process_recording_termination_uses_the_remote_status_through_context() {
        use crate::ssh::health::{ProcessRecordingEnd, ProcessRecordingEndReason::*};

        for (status, expected) in [
            (Some(81), Some(NoLongerVisible)),
            (Some(82), Some(PidReused)),
            (Some(1), None),
            (None, None),
        ] {
            let exit = RemoteDiagnosticExit {
                operation: "SSH process memory".into(),
                status,
                diagnostic: "The selected process is no longer visible.".into(),
            };
            assert_eq!(
                exit.to_string(),
                format!(
                    "Remote SSH process memory failed ({status:?}): The selected process is no longer visible."
                )
            );
            let error = anyhow::Error::new(exit).context("Collecting process memory sample 3");
            assert_eq!(
                ProcessRecordingEnd::from_error(&error, 2),
                expected.map(|reason| ProcessRecordingEnd {
                    sample_index: 2,
                    reason
                })
            );
        }
    }

    #[tokio::test]
    async fn triage_progress_frames_are_bounded_and_separate_from_the_report() {
        let (progress, observed) = watch::channel(0);
        let mut stream = ReportStream {
            progress: Some(progress),
            ..ReportStream::default()
        };
        stream.write(b"w11term-triage-progress\tup").await.unwrap();
        assert_eq!(*observed.borrow(), 0);
        stream
            .write(b"time\nw11term-triage-progress\tdmesg\nw11term-linux-triage-v1\t1000")
            .await
            .unwrap();
        stream.write(b"\t2000\t0\n").await.unwrap();
        assert_eq!(*observed.borrow(), 2);
        assert_eq!(stream.report, b"w11term-linux-triage-v1\t1000\t2000\t0\n");

        let mut invalid = ReportStream::default();
        assert!(
            invalid
                .write(b"w11term-triage-progress\tunknown\n")
                .await
                .is_err()
        );
        let mut repeated = ReportStream::default();
        let complete = b"w11term-triage-progress\tuptime\n";
        repeated.write(complete).await.unwrap();
        assert!(repeated.write(complete).await.is_err());
        assert!(ReportStream::default().write(&[b'x'; 129]).await.is_err());
    }

    #[test]
    fn triage_preserves_binary_evidence_and_rejects_oversized_streams() {
        let encoded = STANDARD.encode([0xff, b'\n']);
        let limit = StreamLimit::default();
        let output = Output::decode(&encoded, limit).unwrap();
        assert_eq!(output.base64.as_deref(), Some(encoded.as_str()));
        assert_eq!(output.text, "\u{fffd}\n");
        assert!(
            Output::decode(&STANDARD.encode(vec![0; STREAM_BYTES]), limit)
                .unwrap()
                .at_byte_limit
        );
        assert!(Output::decode(&STANDARD.encode(vec![0; STREAM_BYTES + 1]), limit).is_err());
        assert!(parse(b"w11term-linux-triage-v1\t1000\t2000\t0\nend\n", limit).is_err());
    }
}
