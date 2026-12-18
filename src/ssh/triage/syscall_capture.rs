use super::{
    ArtifactMessages, ConnectionShare, Target,
    capture_job::{CaptureStop, Kind, validate_job},
    capture_settings, diagnostic_destination, quote,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

mod report;
pub use report::{SyscallCaptureReport, SyscallCaptureReportReview, verify_syscall_capture_report};

static SCRIPT: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| super::tool_help::with_probe(include_str!("syscall-capture.sh")));
const REVIEW_DEADLINE: Duration = Duration::from_secs(8);
pub(crate) const CONTROL_SECONDS: u64 = 155;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SyscallFilter {
    #[default]
    All,
    Files,
    Processes,
    Network,
}

impl SyscallFilter {
    pub const CHOICES: [Self; 4] = [Self::All, Self::Files, Self::Processes, Self::Network];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All calls",
            Self::Files => "Files and descriptors",
            Self::Processes => "Processes and signals",
            Self::Network => "Network and processes",
        }
    }

    fn strace(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Files => "%file,%desc,%process",
            Self::Processes => "%process,%signal",
            Self::Network => "%network,%process",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SyscallOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_pid: Option<u32>,
    /// An optional *single* task in target_pid. Absence means process-wide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tid: Option<u32>,
    #[serde(default)]
    pub program: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub directory: String,
    pub seconds: u8,
    pub max_mib: u8,
    pub string_size: u16,
    pub filter: SyscallFilter,
}

impl SyscallOptions {
    pub const DEFAULT_SECONDS: u8 = 15;
    pub const DEFAULT_MAX_MIB: u8 = 16;
    pub const DEFAULT_STRING_SIZE: u16 = 128;

    pub fn load_settings(path: &Path) -> Result<Self> {
        capture_settings::load::<Self>(path, "syscall capture", 64)?.portable()
    }

    pub fn settings_json(self) -> Result<String> {
        capture_settings::json(self.portable()?)
    }

    fn portable(self) -> Result<Self> {
        ensure!(
            self.target_pid.is_none() && self.target_tid.is_none(),
            "A running PID cannot be saved or restored as a portable command"
        );
        self.validate()
    }

    pub fn validate(self) -> Result<Self> {
        if let Some(tid) = self.target_tid {
            ensure!(
                self.target_pid.is_some(),
                "A thread requires its Linux process ID"
            );
            ensure!(
                (1..=4_194_304).contains(&tid),
                "Enter a valid Linux thread ID"
            );
        }
        if let Some(pid) = self.target_pid {
            ensure!(
                (1..=4_194_304).contains(&pid),
                "Enter a valid Linux process ID"
            );
            ensure!(
                self.program.is_empty() && self.arguments.is_empty() && self.directory.is_empty(),
                "Choose either a running PID or a command with launch options"
            );
        } else {
            ensure!(
                safe_path(&self.program),
                "Choose a Linux executable path or name up to 4096 bytes"
            );
        }
        ensure!(
            self.directory.is_empty()
                || self.directory.starts_with('/') && safe_path(&self.directory),
            "Choose an absolute Linux working directory up to 4096 bytes"
        );
        ensure!(self.arguments.len() <= 64, "Use up to 64 arguments");
        let mut bytes = self.program.len() + self.directory.len();
        for argument in &self.arguments {
            ensure!(
                !argument.contains('\0'),
                "Linux arguments cannot contain NUL"
            );
            bytes += argument.len();
            ensure!(
                bytes <= 8192,
                "Command paths and arguments exceed 8192 bytes"
            );
        }
        ensure!(
            (1..=60).contains(&self.seconds),
            "Trace duration must be 1..=60 seconds"
        );
        ensure!(
            (1..=64).contains(&self.max_mib),
            "Trace output budget must be 1..=64 MiB"
        );
        ensure!(
            (16..=256).contains(&self.string_size),
            "Trace string length must be 16..=256 bytes"
        );
        Ok(self)
    }

    fn max_bytes(&self) -> u64 {
        u64::from(self.max_mib) * 1024 * 1024
    }

    fn strace_arguments(&self, program: &str) -> Vec<String> {
        let mut args = Vec::new();
        if self.target_tid.is_none() {
            args.push("-f".into());
        }
        args.extend(["-I".into(), "1".into()]);
        if self.target_pid.is_none() {
            args.push("--kill-on-exit".into());
        }
        args.extend([
            "-ttt".into(),
            "-T".into(),
            "-yy".into(),
            "-s".into(),
            self.string_size.to_string(),
            "-e".into(),
            format!("trace={}", self.filter.strace()),
            "-o".into(),
            "<private trace stream>".into(),
        ]);
        if let Some(id) = self.target_tid.or(self.target_pid) {
            args.extend(["-p".into(), id.to_string()]);
        } else {
            args.extend(["--".into(), program.into()]);
            args.extend(self.arguments.iter().cloned());
        }
        args
    }
}

fn safe_path(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
}

fn check_before_launch(stop: &CaptureStop) -> Result<()> {
    ensure!(
        !stop.is_requested(),
        "Syscall capture stopped before tracing started"
    );
    Ok(())
}

#[derive(Clone, Serialize)]
pub struct Plan {
    connection_generation: u64,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub host_key_fingerprint: String,
    pub program: String,
    pub directory: String,
    #[serde(skip)]
    identity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_start_ticks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_start_ticks: Option<u64>,
    pub options: SyscallOptions,
    pub strace_arguments: Vec<String>,
    review_id: String,
}

#[derive(Serialize)]
pub struct Capture {
    pub path: PathBuf,
    pub bytes: u64,
    sha256: String,
    pub stop_reason: &'static str,
    pub command_exit_status: Option<u8>,
    #[serde(skip)]
    reviewed: Box<SyscallCaptureReportReview>,
}

impl Plan {
    /// Compare the reviewed identity with an earlier process list selection.
    pub fn matches_process(&self, pid: u32, started: u64) -> bool {
        self.options.target_pid == Some(pid) && process_start(&self.identity) == Some(started)
    }
}

// process_identity in syscall-capture.sh prefixes executable metadata with
// /proc/<pid>/stat starttime, in the same kernel ticks used by SSH Health.
fn process_start(identity: &str) -> Option<u64> {
    let (ticks, metadata) = identity.split_once(':')?;
    if metadata.is_empty() {
        return None;
    }
    ticks.parse().ok()
}

// A thread review must identify the exact task and both lifetimes. A
// process-only reply (including one from an older helper) is not sufficient.
fn thread_identity(identity: &str, tid: u32) -> Result<(u64, u64)> {
    const INVALID: &str = "Invalid thread identity in syscall capture review";
    let fields = identity.splitn(5, ':').collect::<Vec<_>>();
    let [process, "thread", task, thread, metadata] = fields.as_slice() else {
        bail!(INVALID);
    };
    ensure!(*task == tid.to_string() && !metadata.is_empty(), INVALID);
    let ticks = |s: &str| -> Result<u64> {
        ensure!(s.bytes().all(|b| b.is_ascii_digit()), INVALID);
        s.parse().context(INVALID)
    };
    Ok((ticks(process)?, ticks(thread)?))
}

impl Capture {
    /// Digest of the bytes verified during transfer, independent of any local edits.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn options(&self) -> &SyscallOptions {
        &self.reviewed.options
    }
}

impl Target {
    pub fn preview_syscall_capture_blocking(mut self, options: SyscallOptions) -> Result<Plan> {
        crate::ssh::NETWORK.block_on(self.preview_syscall_capture(options))
    }

    pub fn save_syscall_capture_blocking(
        self,
        pane: u64,
        plan: Plan,
        path: PathBuf,
        stop: CaptureStop,
    ) -> Result<Capture> {
        ensure!(
            self.generation == plan.connection_generation,
            "The reviewed SSH connection changed. Review again."
        );
        let job = format!("{:032x}", rand::random::<u128>());
        crate::ssh::NETWORK.block_on(self.capture_with_stop(
            pane,
            plan.options,
            &plan.review_id,
            &job,
            path,
            stop,
        ))
    }

    pub(crate) async fn preview_syscall_capture(
        &mut self,
        options: SyscallOptions,
    ) -> Result<Plan> {
        let options = options.validate()?;
        let (reply, _) = self
            .run_diagnostic(
                "syscall capture review",
                command(&options, None),
                REVIEW_DEADLINE,
                16 * 1024,
            )
            .await?;
        super::tool_help::check_review(&reply, super::tool_help::Tool::Strace)?;
        let line = std::str::from_utf8(&reply)?
            .strip_suffix('\n')
            .context("Incomplete syscall capture review")?;
        let fields: Vec<_> = line.split('\t').collect();
        let ["w11term-syscall-plan-v1", directory, program, identity] = fields.as_slice() else {
            bail!("Invalid syscall capture review");
        };
        ensure!(
            [directory, program]
                .iter()
                .all(|value| value.starts_with('/') && safe_path(value))
                && !identity.is_empty()
                && identity.len() <= 160
                && !identity.chars().any(char::is_control),
            "Invalid executable or directory metadata"
        );
        let (host, user, port, fingerprint) = self.link.verified_endpoint();
        let (process_start_ticks, thread_start_ticks) = options
            .target_tid
            .map(|tid| thread_identity(identity, tid))
            .transpose()?
            .unzip();
        let arguments = options.strace_arguments(program);
        let mut plan = Plan {
            connection_generation: self.generation,
            host: host.into(),
            user: user.into(),
            port,
            host_key_fingerprint: fingerprint.into(),
            program: (*program).into(),
            directory: (*directory).into(),
            identity: (*identity).into(),
            process_start_ticks,
            thread_start_ticks,
            options,
            strace_arguments: arguments,
            review_id: String::new(),
        };
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(&plan)?);
        digest.update(plan.identity.as_bytes());
        plan.review_id = crate::sftp::digest_hex(digest);
        Ok(plan)
    }

    pub(crate) async fn capture_syscalls(
        self,
        pane: u64,
        options: SyscallOptions,
        review_id: &str,
        job: &str,
        path: PathBuf,
    ) -> Result<Capture> {
        self.capture_with_stop(pane, options, review_id, job, path, CaptureStop::default())
            .await
    }

    async fn capture_with_stop(
        mut self,
        pane: u64,
        options: SyscallOptions,
        review_id: &str,
        job: &str,
        path: PathBuf,
        stop: CaptureStop,
    ) -> Result<Capture> {
        check_before_launch(&stop)?;
        let job = validate_job(job)?;
        let review_id = crate::sftp::normalize_sha256(review_id)?;
        let parent = diagnostic_destination(&path, "syscall capture")?.to_owned();
        let plan = self.preview_syscall_capture(options).await?;
        ensure!(
            plan.review_id == review_id,
            "The reviewed target or capture settings changed. Review again."
        );
        let _busy = self.link.try_lock_diagnostic()?;
        let deadline = Duration::from_secs(u64::from(plan.options.seconds) + 72);
        let transfer = tokio::time::timeout(
            deadline,
            capture_and_download(&self.link, &plan, pane, job, &parent, stop),
        );
        let (file, mut capture) = tokio::select! {
            biased;
            _ = self.lease.changed() => bail!("The reviewed SSH pane disconnected during syscall capture"),
            response = transfer => response.context("Syscall capture or SFTP transfer exceeded its deadline")??,
        };
        capture.path = path.clone();
        tokio::task::spawn_blocking(move || -> Result<_> {
            file.persist_noclobber(path)
                .map_err(|error| error.error)
                .context("Saving the syscall trace")?;
            Ok(capture)
        })
        .await?
    }

    pub(crate) fn stop_syscall_capture(&self, pane: u64, job: &str) -> Result<()> {
        self.link
            .capture_jobs()
            .stop(Kind::Syscalls, self.generation, pane, validate_job(job)?)
    }
}

fn command(options: &SyscallOptions, capture: Option<(&Plan, &str)>) -> String {
    let (mode, directory, program, identity, job) = match capture {
        Some((plan, job)) => (
            "capture",
            plan.directory.as_str(),
            plan.program.as_str(),
            plan.identity.as_str(),
            job,
        ),
        None => ("inspect", "", "", "", ""),
    };
    let (mode, target) = match options.target_pid {
        Some(pid) if options.target_tid.is_some() => (format!("{mode}-thread"), pid.to_string()),
        Some(pid) => (format!("{mode}-pid"), pid.to_string()),
        None => (mode.into(), options.program.clone()),
    };
    let mut command = format!(
        "/bin/bash -c {} w11term-syscall-capture {mode} {} {} {} {} {} {} {} {} {} {}",
        quote(&SCRIPT),
        options.seconds,
        options.max_bytes(),
        options.string_size,
        quote(options.filter.strace()),
        quote(&options.directory),
        quote(&target),
        quote(directory),
        quote(program),
        quote(identity),
        quote(job),
    );
    if let Some(tid) = options.target_tid {
        command.push(' ');
        command.push_str(&quote(&tid.to_string()));
    }
    for argument in &options.arguments {
        command.push(' ');
        command.push_str(&quote(argument));
    }
    command
}

async fn capture_and_download(
    link: &ConnectionShare,
    plan: &Plan,
    pane: u64,
    job: &str,
    parent: &Path,
    stop: CaptureStop,
) -> Result<(tempfile::NamedTempFile, Capture)> {
    check_before_launch(&stop)?;
    let registration = link.capture_jobs().register(
        Kind::Syscalls,
        plan.connection_generation,
        pane,
        job,
        &stop,
    )?;
    let mut guard = link
        .open_session()
        .await
        .context("Opening syscall trace channel")?;
    let channel = guard.channel();
    check_before_launch(&stop)?;
    channel
        .exec(true, command(&plan.options, Some((plan, job))))
        .await?;
    let mut messages = ArtifactMessages::new("Syscall capture");
    let line = stop.ready(&mut messages, channel).await?;
    drop(registration);
    let fields: Vec<_> = line.split('\t').collect();
    let ["w11term-syscall-ready-v1", reason, code, size, hash] = fields.as_slice() else {
        bail!("Invalid syscall capture completion record");
    };
    let bytes: u64 = size
        .trim()
        .parse()
        .context("Reading syscall capture size")?;
    ensure!(
        (1..=plan.options.max_bytes()).contains(&bytes),
        "Remote syscall capture exceeded its reviewed byte budget"
    );
    let (stop_reason, command_exit_status) = match (*reason, *code) {
        ("exit", code) if plan.options.target_pid.is_none() => {
            ("command-exited", Some(code.parse::<u8>()?))
        }
        ("detached", "-") if plan.options.target_pid.is_some() => ("detached", None),
        ("bytes", "-") if bytes == plan.options.max_bytes() => ("byte-budget", None),
        ("stopped", "-") => ("stopped", None),
        ("time", "-") => ("time-limit", None),
        _ => bail!("Unknown syscall capture outcome"),
    };
    let sha256 = crate::sftp::normalize_sha256(hash)?;
    let remote = format!("/tmp/w11term-strace-{job}/trace.strace");
    let file = crate::sftp::stage_diagnostic_download(
        link.session_opener(),
        &remote,
        parent,
        bytes,
        &sha256,
    )
    .await?;
    channel.data(b"verified\n".as_slice()).await?;
    channel.eof().await?;
    ensure!(
        messages.line(channel).await? == "w11term-syscall-complete-v1",
        "The syscall capture cleanup was not acknowledged"
    );
    messages.finish(channel).await?;
    Ok((
        file,
        Capture {
            path: PathBuf::new(),
            bytes,
            sha256,
            stop_reason,
            command_exit_status,
            reviewed: Box::new(plan.into()),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_identity_uses_the_process_start_not_executable_metadata() {
        assert_eq!(
            process_start("4294967297:123:456:2026-01-01 00:00:00"),
            Some(4294967297)
        );
        for malformed in ["", "7", "7:", ":7", "pid:7", "18446744073709551616:7"] {
            assert_eq!(process_start(malformed), None);
        }
    }

    #[test]
    fn thread_review_requires_both_start_times_and_the_requested_task() {
        assert_eq!(
            thread_identity("4294967297:thread:43:4294967298:12:34:executable", 43).unwrap(),
            (4294967297, 4294967298)
        );
        for identity in [
            "7:exe",
            "7:thread:44:9:exe",
            "7:thread:43:9:",
            "7:thread:43:9",
            "7:pid:43:9:exe",
            "x:thread:43:9:exe",
            "7:thread:43:+9:exe",
            "7:thread:43:18446744073709551616:exe",
        ] {
            assert!(thread_identity(identity, 43).is_err(), "{identity}");
        }
    }

    #[test]
    fn stop_requested_before_launch_prevents_the_command() {
        let stop = CaptureStop::default();
        stop.request();
        assert!(check_before_launch(&stop).is_err());
    }
}
