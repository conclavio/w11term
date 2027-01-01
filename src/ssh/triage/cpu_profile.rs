use super::{
    Target,
    capture_job::{CaptureStop, Kind, validate_job},
    diagnostic_destination, quote,
};
use crate::cpu_profile::{MAX_DEPTH, MAX_FILE_BYTES, MAX_FRAMES};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    io::{BufWriter, Seek, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const SUPERVISOR: &str = include_str!("cpu-profile-supervisor.sh");
const WORKER: &str = concat!(
    include_str!("tool-probe.sh"),
    "\n",
    include_str!("cpu-perf-data.sh"),
    include_str!("cpu-profile-worker.sh")
);
const RUNNER: &str = include_str!("cpu-launch-command.sh");
const MAX_SECONDS: u8 = 30;
const EVENT: &str = "cpu-clock:u";
const RECORD_KIB: usize = 32 * 1024;
const STACKS_KIB: usize = 4 * 1024;
const PROCESS_WIRE_BYTES: usize = 4096;
const ROOT_LABEL_BYTES: usize = 256;
const EXTRA_WORK_SECONDS: u64 = 12;
const SSH_MARGIN_SECONDS: u64 = 6;
// Review now starts perf on a disposable process. Give cold startup the
// same allowance as the non-sampling work in an actual recording.
const PROBE_SECONDS: u64 = EXTRA_WORK_SECONDS;
const REVIEW_TIMEOUT_SECONDS: u64 = PROBE_SECONDS + SSH_MARGIN_SECONDS;
const END_MARKER: &[u8] = b"\nw11term-cpu-profile-end\n";
const STOP_MARKER: &[u8] = b"w11term-cpu-profile-stopped-v1\n";
pub(crate) mod launch;
mod raw;
mod report;
mod settings;
pub use launch::CpuWorkloadOutcome;
pub use raw::PerfDataArtifact;
pub use report::{
    Artifact as CpuProfileReportArtifact, CpuProfileCaptureReport,
    Review as CpuProfileReportReview, Sampling as CpuProfileSampling,
    SamplingField as CpuProfileSamplingField, Target as CpuProfileReportTarget,
    verify_cpu_profile_report,
};
pub use settings::CpuCaptureSettings;
pub const PERF_DATA_TRANSFER_SECONDS: u64 = 60;
// A command capture rechecks the plan before the recording. Allow both
// SSH deadlines and keep the existing ten seconds for local processing.
pub(crate) const CONTROL_TIMEOUT_SECONDS: u64 =
    REVIEW_TIMEOUT_SECONDS + MAX_SECONDS as u64 + EXTRA_WORK_SECONDS + SSH_MARGIN_SECONDS + 10;

fn review_error(error: anyhow::Error) -> anyhow::Error {
    if error
        .downcast_ref::<super::RemoteDiagnosticExit>()
        .is_some_and(|exit| exit.status == Some(124))
    {
        error.context(format!(
            "CPU profile review timed out after {PROBE_SECONDS} seconds. Check whether perf starts on the SSH host and try again."
        ))
    } else {
        error
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CpuProfileOptions {
    pub target_pid: NonZeroU32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tid: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_start_ticks: Option<u64>,
    pub seconds: u8,
    pub frequency: u8,
    pub call_graph: CpuCallGraph,
}

impl CpuProfileOptions {
    pub const DEFAULT_SECONDS: u8 = 10;
    pub const DEFAULT_FREQUENCY: u8 = 99;

    pub fn validate(self) -> Result<Self> {
        ensure!(
            i32::try_from(self.target_pid.get()).is_ok(),
            "Invalid Linux PID"
        );
        ensure!(
            self.target_tid
                .is_none_or(|tid| i32::try_from(tid.get()).is_ok()),
            "Invalid Linux TID"
        );
        ensure!(
            self.target_tid.is_some() || self.thread_start_ticks.is_none(),
            "Thread start ticks require a target TID"
        );
        validate_sampling(self.seconds, self.frequency)?;
        Ok(self)
    }

    pub fn validate_capture(self) -> Result<Self> {
        self.validate()?;
        ensure!(
            self.target_tid.is_none() || self.thread_start_ticks.is_some(),
            "Review the thread again and provide its start ticks"
        );
        Ok(self)
    }

    fn worker_seconds(self) -> u64 {
        u64::from(self.seconds) + EXTRA_WORK_SECONDS
    }
}

fn validate_sampling(seconds: u8, frequency: u8) -> Result<()> {
    ensure!(
        (1..=MAX_SECONDS).contains(&seconds),
        "CPU profile duration must be 1..={MAX_SECONDS} seconds"
    );
    ensure!(
        (1..=199).contains(&frequency),
        "CPU profile frequency must be 1..=199 Hz"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CpuCallGraph {
    #[default]
    Fp,
    Dwarf,
}

impl CpuCallGraph {
    fn perf_argument(self) -> &'static str {
        match self {
            Self::Fp => "fp",
            Self::Dwarf => "dwarf,8192",
        }
    }
}

#[derive(Clone, Serialize)]
pub struct CpuProfilePlan {
    pub connection_generation: u64,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub host_key_fingerprint: String,
    pub process_name: String,
    pub process_start_ticks: u64,
    pub options: CpuProfileOptions,
    pub event: &'static str,
    pub deadline_seconds: u64,
    pub max_recording_bytes: usize,
    pub max_stack_output_bytes: usize,
}

impl Target {
    pub fn preview_cpu_profile_blocking(
        self,
        options: CpuProfileOptions,
    ) -> Result<CpuProfilePlan> {
        crate::ssh::NETWORK.block_on(self.preview_cpu_profile(options))
    }

    pub fn save_cpu_profile_blocking(
        self,
        plan: &CpuProfilePlan,
        path: &Path,
    ) -> Result<CpuProfileSummary> {
        self.save_cpu_profile_artifacts_blocking(plan, path, None)
    }

    pub fn save_cpu_profile_artifacts_blocking(
        self,
        plan: &CpuProfilePlan,
        path: &Path,
        perf_data: Option<&Path>,
    ) -> Result<CpuProfileSummary> {
        self.save_cpu_profile_artifacts_with_stop_blocking(plan, path, perf_data, None)
    }

    pub fn save_cpu_profile_artifacts_with_stop_blocking(
        self,
        plan: &CpuProfilePlan,
        path: &Path,
        perf_data: Option<&Path>,
        stop: Option<&CaptureStop>,
    ) -> Result<CpuProfileSummary> {
        let (host, user, port, fingerprint) = self.link.verified_endpoint();
        ensure!(
            plan.connection_generation == self.generation
                && (host, user, port, fingerprint)
                    == (
                        plan.host.as_str(),
                        plan.user.as_str(),
                        plan.port,
                        plan.host_key_fingerprint.as_str(),
                    ),
            "The reviewed SSH connection changed. Review the process again."
        );
        Recording::check_destinations(path, perf_data, None)?;
        crate::ssh::NETWORK
            .block_on(self.capture_cpu_profile(
                plan.options,
                plan.process_start_ticks,
                perf_data.map(Path::to_owned),
                stop,
            ))?
            .save(path)
    }

    pub(crate) async fn preview_cpu_profile(
        mut self,
        options: CpuProfileOptions,
    ) -> Result<CpuProfilePlan> {
        let mut options = options.validate()?;
        let (bytes, _) = self
            .run_diagnostic(
                "Linux CPU profile preview",
                command(options, None, false),
                Duration::from_secs(REVIEW_TIMEOUT_SECONDS),
                PROCESS_WIRE_BYTES,
            )
            .await
            .map_err(review_error)?;
        super::tool_help::check_review(&bytes, super::tool_help::Tool::Perf)?;
        let (ticks, name, remainder) = process_header(&bytes, &mut options)?;
        ensure!(
            remainder.is_empty(),
            "Unexpected CPU profile preview output"
        );
        let (host, user, port, fingerprint) = self.link.verified_endpoint();
        Ok(CpuProfilePlan {
            connection_generation: self.generation,
            host: host.into(),
            user: user.into(),
            port,
            host_key_fingerprint: fingerprint.into(),
            process_name: crate::events::display_field(&name),
            process_start_ticks: ticks,
            options,
            event: EVENT,
            deadline_seconds: options.worker_seconds() + SSH_MARGIN_SECONDS,
            max_recording_bytes: RECORD_KIB * 1024,
            max_stack_output_bytes: STACKS_KIB * 1024,
        })
    }

    pub(crate) async fn capture_registered_cpu_profile(
        self,
        pane: u64,
        options: CpuProfileOptions,
        expected_ticks: u64,
        job: &str,
        perf_data: Option<PathBuf>,
    ) -> Result<Recording> {
        let job = validate_job(job)?;
        let link = self.link.clone();
        let stop = CaptureStop::default();
        let _active =
            link.capture_jobs()
                .register(Kind::CpuProfiles, self.generation, pane, job, &stop)?;
        self.capture_cpu_profile(options, expected_ticks, perf_data, Some(&stop))
            .await
    }

    pub(crate) fn stop_cpu_profile_capture(&self, pane: u64, job: &str) -> Result<()> {
        self.link
            .capture_jobs()
            .stop(Kind::CpuProfiles, self.generation, pane, validate_job(job)?)
    }

    pub(crate) async fn capture_cpu_profile(
        mut self,
        options: CpuProfileOptions,
        expected_ticks: u64,
        perf_data: Option<PathBuf>,
        stop: Option<&CaptureStop>,
    ) -> Result<Recording> {
        let mut options = options.validate_capture()?;
        let raw = perf_data.is_some();
        let deadline = options.worker_seconds() + transfer_seconds(raw);
        let (bytes, stderr, perf_data) = self
            .read_profile_output(
                "Linux CPU profile",
                command(options, Some(expected_ticks), raw),
                Duration::from_secs(deadline + SSH_MARGIN_SECONDS),
                STACKS_KIB * 1024 + PROCESS_WIRE_BYTES + END_MARKER.len() + STOP_MARKER.len(),
                perf_data,
                stop,
            )
            .await?;
        let (ticks, name, remainder) = process_header(&bytes, &mut options)?;
        ensure!(
            ticks == expected_ticks,
            "The CPU profile process identity changed"
        );
        let stopped = remainder.strip_prefix(STOP_MARKER);
        let samples = stopped
            .unwrap_or(remainder)
            .strip_suffix(END_MARKER)
            .context("The CPU profile response is incomplete")?;
        let stderr = String::from_utf8_lossy(&stderr);
        let diagnostics = stderr
            .lines()
            .map(crate::events::display_field)
            .filter(|line| !line.is_empty())
            .collect();
        let root = match options.target_tid {
            Some(tid) => format!("{name} [TID {tid}]"),
            None => name.clone(),
        };
        let folded = fold(
            &String::from_utf8_lossy(samples),
            options.target_tid.unwrap_or(options.target_pid),
            &root,
        )
        .with_context(|| {
            let message = crate::events::display_field(&stderr);
            if message.is_empty() {
                "Reading perf script samples".to_string()
            } else {
                format!("Reading perf script samples ({message})")
            }
        })
        .map(|mut folded| {
            folded.summary.diagnostics = diagnostics;
            folded.summary.stopped_by_user = stopped.is_some();
            folded
        });
        let reviewed = report::Review::process(
            self.link.verified_endpoint(),
            options,
            crate::events::display_field(&name),
            ticks,
            raw,
        );
        Ok(Recording {
            folded,
            perf_data,
            reviewed,
        })
    }
}

fn transfer_seconds(raw: bool) -> u64 {
    u64::from(raw) * PERF_DATA_TRANSFER_SECONDS
}

fn command(options: CpuProfileOptions, expected_ticks: Option<u64>, raw: bool) -> String {
    let (mode, deadline) = match (expected_ticks, raw) {
        (Some(_), true) => (
            "capture-raw",
            options.worker_seconds() + PERF_DATA_TRANSFER_SECONDS,
        ),
        (Some(_), false) => ("capture", options.worker_seconds()),
        (None, _) => ("inspect", PROBE_SECONDS),
    };
    let worker = format!("runner={}\n{WORKER}", quote(RUNNER));
    let thread = options.target_tid.map_or_else(String::new, |tid| {
        let start = options
            .thread_start_ticks
            .map_or_else(|| "-".to_owned(), |n| n.to_string());
        format!(" {tid} {start}")
    });
    format!(
        "/bin/sh -c {} w11term-cpu-profile {} {deadline} {mode} {} {} {} {} {} {RECORD_KIB} {STACKS_KIB}{thread}",
        quote(SUPERVISOR),
        quote(&worker),
        options.target_pid,
        expected_ticks.unwrap_or_default(),
        options.seconds,
        options.frequency,
        options.call_graph.perf_argument(),
    )
}

// Bind the reviewed thread's start time on preview. A capture must echo
// exactly that identity, even when the thread is the process leader.
fn process_header<'a>(
    bytes: &'a [u8],
    options: &mut CpuProfileOptions,
) -> Result<(u64, String, &'a [u8])> {
    let boundary = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .context("Missing CPU profile process header")?;
    let header = &bytes[..boundary];
    let remainder = &bytes[boundary + 1..];
    ensure!(
        header.len() <= PROCESS_WIRE_BYTES,
        "CPU profile process header exceeds its byte limit"
    );
    let mut fields = std::str::from_utf8(header)?.split('\t');
    let version = fields.next();
    let ticks = fields
        .next()
        .context("Missing CPU profile process start time")?
        .parse()?;
    let name = fields.next().context("Missing CPU profile process name")?;
    let thread = match (version, options.target_tid) {
        (Some("w11term-cpu-profile-v1"), None) => None,
        (Some("w11term-cpu-thread-v1"), Some(tid)) => {
            let actual: NonZeroU32 = fields.next().context("Missing CPU profile TID")?.parse()?;
            let start = fields
                .next()
                .context("Missing CPU profile thread start time")?
                .parse()?;
            ensure!(
                actual == tid
                    && options
                        .thread_start_ticks
                        .is_none_or(|expected| expected == start),
                "The CPU profile thread identity changed"
            );
            Some(start)
        }
        _ => anyhow::bail!("Unexpected CPU profile process or thread scope"),
    };
    ensure!(
        fields.next().is_none(),
        "Unexpected CPU profile header fields"
    );
    let name = STANDARD
        .decode(name)
        .context("Invalid profile process name")?;
    options.thread_start_ticks = thread;
    Ok((ticks, String::from_utf8_lossy(&name).into(), remainder))
}

#[derive(Default)]
pub(crate) struct Folded {
    // Each key ends in a separator so a frame and its descendants share a
    // contiguous prefix in sorted order, even when other symbols start alike.
    stacks: BTreeMap<String, u64>,
    bytes: u64,
    summary: CpuProfileSummary,
}

#[derive(Default, Serialize)]
pub struct CpuProfileSummary {
    pub samples: u64,
    pub distinct_stacks: usize,
    pub unresolved_frames: u64,
    pub diagnostics: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped_by_user: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workload: Option<CpuWorkloadOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perf_data: Option<PerfDataArtifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perf_data_warning: Option<String>,
    #[serde(skip)]
    pub capture_report: Option<Arc<CpuProfileCaptureReport>>,
}

pub(crate) struct Recording {
    folded: Result<Folded>,
    perf_data: Option<raw::Staged>,
    reviewed: report::Review,
}

impl Recording {
    pub(crate) fn check_destinations(
        folded: &Path,
        perf_data: Option<&Path>,
        report: Option<&Path>,
    ) -> Result<()> {
        let destinations = [
            (Some(folded), "folded CPU profile"),
            (perf_data, "raw perf recording"),
            (report, "CPU profile report"),
        ];
        let mut checked: Vec<(PathBuf, String)> = Vec::new();
        for (path, label) in destinations {
            let Some(path) = path else { continue };
            let directory = diagnostic_destination(path, label)?;
            if perf_data.is_some() || report.is_some() {
                let directory = directory.canonicalize()?;
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                ensure!(
                    !checked.iter().any(|(existing_dir, existing_name)| {
                        &directory == existing_dir && name.eq_ignore_ascii_case(existing_name)
                    }),
                    "Choose different destinations for the CPU profile, raw recording and report"
                );
                checked.push((directory, name.into_owned()));
            }
        }
        Ok(())
    }

    pub(crate) fn save(self, path: &Path) -> Result<CpuProfileSummary> {
        let folded = self.folded.and_then(|folded| folded.save(path));
        let (mut summary, artifact) = match (folded, self.perf_data.map(raw::Staged::save)) {
            (folded, None) => folded,
            (Ok((mut summary, artifact)), Some(Ok(raw))) => {
                summary.perf_data = Some(raw);
                Ok((summary, artifact))
            }
            (Ok((mut summary, artifact)), Some(Err(error))) => {
                summary.perf_data_warning =
                    Some(format!("Raw perf recording could not be saved. {error:#}"));
                Ok((summary, artifact))
            }
            (Err(error), Some(Ok(raw))) => Err(error).with_context(|| {
                format!(
                    "Raw perf recording saved to {}. The folded profile could not be saved",
                    raw.path.display()
                )
            }),
            (Err(error), Some(Err(raw_error))) => Err(error).context(format!(
                "Raw perf recording could not be saved. {raw_error:#}"
            )),
        }?;
        summary.capture_report = Some(Arc::new(CpuProfileCaptureReport::new(
            artifact,
            self.reviewed,
            &summary,
        )));
        Ok(summary)
    }
}

impl Folded {
    pub(crate) fn check_destination(path: &Path) -> Result<&Path> {
        diagnostic_destination(path, "folded CPU profile")
    }

    fn count_stack(&mut self, stack: String, byte_limit: u64) -> Result<()> {
        let entry = self.stacks.entry(stack);
        let added = match &entry {
            // The final separator becomes a space, followed by a count and LF.
            Entry::Vacant(slot) => slot.key().len() as u64 + 2,
            Entry::Occupied(slot) => {
                let count = *slot.get();
                u64::from((count + 1).ilog10() - count.ilog10())
            }
        };
        ensure!(
            self.bytes + added <= byte_limit,
            "The folded CPU profile exceeds its {byte_limit}-byte limit"
        );
        *entry.or_insert(0) += 1;
        self.bytes += added;
        self.summary.samples += 1;
        Ok(())
    }

    fn check_frame_limit(&self, limit: usize) -> Result<()> {
        let mut previous: &[u8] = &[];
        let mut frames = 0;
        for stack in self.stacks.keys() {
            let bytes = stack.as_bytes();
            let shared_bytes = bytes
                .iter()
                .zip(previous)
                .take_while(|(a, b)| a == b)
                .count();
            frames += bytes[shared_bytes..]
                .iter()
                .filter(|&&byte| byte == b';')
                .count();
            ensure!(
                frames <= limit,
                "The folded CPU profile exceeds {limit} frames"
            );
            previous = bytes;
        }
        Ok(())
    }

    fn save(self, path: &Path) -> Result<(CpuProfileSummary, report::Artifact)> {
        let directory = Self::check_destination(path)?;
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut writer = BufWriter::new(staged.as_file_mut());
            for (stack, count) in self.stacks {
                let stack = stack.strip_suffix(';').expect("folded stack terminator");
                writeln!(writer, "{stack} {count}")?;
            }
            writer.flush()?;
        }
        staged.as_file().sync_all()?;
        let file = staged.as_file_mut();
        let bytes = file.metadata()?.len();
        ensure!(
            bytes == self.bytes,
            "The folded CPU profile size changed while saving"
        );
        file.rewind()?;
        let sha256 = crate::sftp::hash_local_handle(
            file,
            bytes,
            None,
            &crate::sftp::TransferCancel::default(),
        )
        .context("Hashing the folded CPU profile")?;
        staged
            .persist_noclobber(path)
            .map_err(|error| error.error)
            .context("Saving the folded CPU profile")?;
        Ok((self.summary, report::Artifact::new(path, bytes, sha256)))
    }
}

fn fold(input: &str, pid: impl Into<Option<NonZeroU32>>, process: &str) -> Result<Folded> {
    fold_with_limits(input, pid.into(), process, MAX_FILE_BYTES, MAX_FRAMES)
}

fn fold_with_limits(
    input: &str,
    pid: Option<NonZeroU32>,
    process: &str,
    byte_limit: u64,
    frame_limit: usize,
) -> Result<Folded> {
    let mut result = Folded::default();
    let process = root_label(process);
    // perf script emits leaf through caller. Fold samples in caller-to-leaf order.
    let mut stack: Option<Vec<String>> = None;
    for line in input.lines() {
        let text = line.trim();
        if let Some((reported, inline_frame)) = sample_header(text) {
            // A numeric ID can also look like a hex address. Reject a foreign
            // sample before it can become a frame in the previous stack.
            ensure!(
                pid.is_none_or(|expected| reported == expected),
                "Unexpected perf script sample header for another process or thread"
            );
            finish_sample(&mut result, &process, stack.take(), byte_limit)?;
            let mut frames = Vec::new();
            if !inline_frame.is_empty() {
                push_frame(&mut result, &mut frames, inline_frame)?;
            }
            stack = Some(frames);
        } else if text.is_empty() {
            finish_sample(&mut result, &process, stack.take(), byte_limit)?;
        } else {
            let frames = stack
                .as_mut()
                .context("Unexpected perf script sample header")?;
            push_frame(&mut result, frames, text)?;
        }
    }
    finish_sample(&mut result, &process, stack, byte_limit)?;
    ensure!(result.summary.samples > 0, "perf recorded no CPU samples");
    result.check_frame_limit(frame_limit)?;
    result.summary.distinct_stacks = result.stacks.len();
    Ok(result)
}

fn sample_header(line: &str) -> Option<(NonZeroU32, &str)> {
    let (prefix, event) = line.split_once(": ")?;
    let mut parts = prefix.split_ascii_whitespace();
    let reported_pid: NonZeroU32 = parts.next()?.parse().ok()?;
    if !parts.next()?.contains('.') || parts.next().is_some() {
        return None;
    }
    let event = event.trim_start();
    event
        .strip_prefix("cpu-clock:u:")
        .or_else(|| event.strip_prefix("cpu-clock:"))
        .map(|frame| (reported_pid, frame.trim()))
}

fn push_frame(result: &mut Folded, stack: &mut Vec<String>, frame: &str) -> Result<()> {
    let (address, details) = frame
        .split_once(char::is_whitespace)
        .context("Missing perf script frame address or symbol")?;
    ensure!(
        u64::from_str_radix(address.trim_start_matches("0x"), 16).is_ok(),
        "Invalid perf script frame address"
    );
    let (symbol, dso) = details
        .trim()
        .strip_suffix(')')
        .and_then(|details| details.rsplit_once(" ("))
        .context("Missing perf script frame binary")?;
    ensure!(
        stack.len() < MAX_DEPTH - 1,
        "CPU sample exceeds the stack depth limit"
    );
    let unknown = symbol.is_empty()
        || symbol == "[unknown]"
        || symbol
            .strip_prefix("0x")
            .is_some_and(|value| u64::from_str_radix(value, 16).is_ok());
    let label = if unknown {
        result.summary.unresolved_frames += 1;
        format!("[unknown 0x{} in {dso}]", address.trim_start_matches("0x"))
    } else {
        symbol.to_string()
    };
    stack.push(frame_label(&label));
    Ok(())
}

fn frame_label(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "[unnamed]".into();
    }
    text.chars()
        .map(|character| {
            if character == ';' || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect()
}

fn root_label(text: &str) -> String {
    // The file reader recognizes a leading BOM. Keep it out of the root name
    // so it cannot turn the first saved frame into an empty name.
    let mut name =
        frame_label(text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}'));
    if name.len() > ROOT_LABEL_BYTES {
        name.truncate(name.floor_char_boundary(ROOT_LABEL_BYTES - '…'.len_utf8()));
        name.push('…');
    }
    name
}

fn finish_sample(
    result: &mut Folded,
    process: &str,
    stack: Option<Vec<String>>,
    byte_limit: u64,
) -> Result<()> {
    if let Some(stack) = stack {
        ensure!(!stack.is_empty(), "CPU sample has no stack frames");
        let bytes = process.len() + 1 + stack.iter().map(|frame| frame.len() + 1).sum::<usize>();
        let mut name = String::with_capacity(bytes);
        name.push_str(process);
        name.push(';');
        for frame in stack.into_iter().rev() {
            name.push_str(&frame);
            name.push(';');
        }
        result.count_stack(name, byte_limit)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_deadline_is_reported_separately_from_a_permission_failure() {
        let failed = |status| {
            review_error(
                super::super::RemoteDiagnosticExit {
                    operation: "CPU profile".into(),
                    status: Some(status),
                    diagnostic: "access denied".into(),
                }
                .into(),
            )
        };
        assert!(
            failed(124)
                .to_string()
                .contains("timed out after 12 seconds")
        );
        assert!(failed(2).to_string().contains("access denied"));
    }

    #[test]
    fn folds_callers_before_leaves_and_counts_identical_stacks() {
        let input = concat!(
            "  42 158.570607: cpu-clock:u: \n",
            "\t    1a2b work(int) (/bin/test)\n",
            "\t    fe01 start (/bin/test)\n\n",
            "  42 158.580607: cpu-clock:u: \n",
            "\t    1a3f work(int) (/bin/test)\n",
            "\t    fe01 start (/bin/test)\n\n",
            "  42 158.590607: cpu-clock:u:     abcd [unknown] ([unknown])\n",
        );
        let result = fold(input, NonZeroU32::new(42).unwrap(), "test;app").unwrap();
        assert_eq!(result.stacks["test_app;start;work(int);"], 2);
        assert_eq!(result.stacks["test_app;[unknown 0xabcd in [unknown]];"], 1);
        assert_eq!(result.summary.samples, 3);
        assert_eq!(result.summary.distinct_stacks, 2);
        assert_eq!(result.summary.unresolved_frames, 1);
    }

    #[test]
    fn review_does_not_widen_the_leader_thread_to_the_whole_process() {
        let pid = NonZeroU32::new(42).unwrap();
        let mut options = CpuProfileOptions {
            target_pid: pid,
            target_tid: Some(pid),
            thread_start_ticks: None,
            seconds: 2,
            frequency: 99,
            call_graph: CpuCallGraph::Fp,
        };
        let whole = b"w11term-cpu-profile-v1\t70\td29ya2Vy\n";
        let thread = b"w11term-cpu-thread-v1\t70\td29ya2Vy\t42\t70\n";
        assert!(options.validate_capture().is_err());
        assert!(process_header(whole, &mut options).is_err());
        assert!(command(options, None, false).ends_with(" 42 -"));
        assert_eq!(process_header(thread, &mut options).unwrap().0, 70);
        assert_eq!(options.thread_start_ticks, Some(70));
        assert!(options.validate_capture().is_ok());
        assert!(command(options, Some(70), true).ends_with(" 42 70"));
        assert!(
            process_header(
                b"w11term-cpu-thread-v1\t70\td29ya2Vy\t42\t71\n",
                &mut options
            )
            .is_err()
        );
        assert_eq!(options.thread_start_ticks, Some(70));
        options.target_tid = None;
        assert!(options.validate().is_err());
        options.thread_start_ticks = None;
        assert!(process_header(thread, &mut options).is_err());
        assert!(process_header(whole, &mut options).is_ok());
    }

    #[test]
    fn rejects_missing_frames_and_samples_for_another_process() {
        let pid = NonZeroU32::new(42).unwrap();
        assert!(fold("", pid, "test").is_err());
        assert!(fold("42 19.8: cpu-clock:u:\n", pid, "test").is_err());
        assert!(fold("43 19.8: cpu-clock:u: 123 abc (test)\n", pid, "test").is_err());
    }

    #[test]
    fn folded_size_counts_utf8_and_serialized_separators() {
        let input = concat!(
            "42 12.50: cpu-clock:u: ab café (prog)\n",
            "42 12.60: cpu-clock:u: ab other (prog)\n",
        );
        let expected = "p;café 1\np;other 1\n";
        let bytes = expected.len() as u64;
        let folded = fold_with_limits(input, None, "p", bytes, MAX_FRAMES).unwrap();
        assert_eq!(folded.bytes, bytes);
        assert!(fold_with_limits(input, None, "p", bytes - 1, MAX_FRAMES).is_err());
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("profile.folded");
        folded.save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(
            crate::cpu_profile::Profile::open(&path)
                .unwrap()
                .frame(0)
                .samples,
            2
        );
    }

    #[test]
    fn duplicate_stacks_add_bytes_only_when_the_count_grows() {
        let sample = "42 12.50: cpu-clock:u: ab worker (prog)\n";
        let bytes = "p;worker 9\n".len() as u64;
        let folded = fold_with_limits(&sample.repeat(9), None, "p", bytes, MAX_FRAMES).unwrap();
        assert_eq!(folded.stacks["p;worker;"], 9);
        assert_eq!(folded.bytes, bytes);
        assert!(fold_with_limits(&sample.repeat(10), None, "p", bytes, MAX_FRAMES).is_err());
        let folded =
            fold_with_limits(&sample.repeat(10), None, "p", bytes + 1, MAX_FRAMES).unwrap();
        assert_eq!(folded.stacks["p;worker;"], 10);
        assert_eq!(folded.bytes, bytes + 1);
    }

    #[test]
    fn frame_budget_counts_exact_paths_and_keeps_shared_ancestors() {
        let input = concat!(
            "42 12.50: cpu-clock:u: ab a (prog)\n",
            "42 12.50: cpu-clock:u: ab a- (prog)\n",
            "42 12.50: cpu-clock:u: ab x (prog)\n",
            "cd a (prog)\n",
            "42 12.50: cpu-clock:u: ab az (prog)\n",
        );
        let folded = fold_with_limits(input, None, "p", MAX_FILE_BYTES, 5).unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("profile.folded");
        folded.save(&path).unwrap();
        let profile = crate::cpu_profile::Profile::open(&path).unwrap();
        assert!(profile.has_frame(5));
        assert!(!profile.has_frame(6));
        assert!(fold_with_limits(input, None, "p", MAX_FILE_BYTES, 4).is_err());
    }

    #[test]
    fn root_label_preserves_utf8_and_never_emits_a_bom_prefix() {
        let ordinary = "é".repeat(128);
        assert_eq!(root_label(&ordinary), ordinary);
        let prefix = "é".repeat(126);
        let longer = format!("{prefix}🌎 more");
        let capped = root_label(&longer);
        assert_eq!(capped, format!("{prefix}…"));
        assert!(capped.len() <= ROOT_LABEL_BYTES);
        assert_eq!(root_label(" \u{feff} \u{feff} "), "[unnamed]");
    }
}
