//! Local, current-user-only automation. Control requests never focus a desktop window.
use crate::{
    command_reference::{self, Platform},
    diagnostic_history::Artifact,
    options::{DiagnosticLaunch, DiagnosticReports, TabColor},
    pane_layout::{Axis, Direction},
    session::{Command, PaneDescription},
    tabs::{LayoutDirection, TabTitle},
    terminal::Snapshot,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    num::{NonZeroU16, NonZeroU64, NonZeroUsize},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer},
    sync::{mpsc, oneshot},
};
use wezterm_term::TerminalSize;
use windows::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};
mod command_history;
mod compare_command_output;
mod find;
mod find_command_output;
pub use find::FindResults;
mod group_files;
mod local_forwards;
mod notifications;
mod pane_text;
pub use pane_text::{PaneTextComparison, PaneTextReference};
mod registry;
pub(crate) mod security;
pub use security::is_elevated;
mod sftp_folder_comparison;
mod sftp_transfers;
mod ssh_groups;
mod triage;
mod tui_wait;
pub use tui_wait::WaitForRustmushTui;
mod workspace_preview;
pub use crate::ssh::triage::cpu_profile::{
    CpuCallGraph, CpuProfileOptions, launch::CpuLaunchOptions,
};
pub use crate::ssh::triage::packet_capture::PacketCaptureOptions;
pub use crate::ssh::triage::syscall_capture::{SyscallFilter, SyscallOptions};
pub use command_history::{CommandOutputFile, CommandStatus};
pub use compare_command_output::{CommandOutputComparison, CommandOutputReference};
pub use find_command_output::FindCommandOutput;
pub use group_files::GroupFileCapture;
pub use local_forwards::{LocalForwardOperation, LocalForwardReply, LocalForwardTarget};
pub use registry::{
    PaneTransfer, Registry, WindowId, WindowMode, WindowPresentation, native_window_matches,
};
use security::PipeSecurity;
pub use sftp_folder_comparison::{
    SFTP_DEPLOYMENT_MAX_TARGETS, SftpDeploymentBatch, SftpDeploymentFindings,
    SftpDeploymentSummary, SftpDeploymentTarget, SftpFolderReference, SftpFolderSelection,
    SftpRosterMember, SftpRosterSelection, SftpRosterSnapshot,
};
pub use sftp_transfers::{SftpCancelState, SftpTransferStatus};
pub use ssh_groups::{SshGroupHealthLaunch, SshGroupHealthLaunchSource};
pub use triage::{
    LinuxTriageBatchReceipt, RetainedGroupRollout, WaitForDockerEvent, WaitForSshHealth,
    WaitForSshLog,
};

pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_SSH_GROUP_OUTPUT_LINES: usize = 128;
const MAX_LINE: usize = MAX_BYTES * 2;
const TIMEOUT: Duration = Duration::from_secs(10);
const DIAGNOSTIC_OPEN_TIMEOUT: Duration = Duration::from_secs(30);
pub type CapturePng =
    Arc<dyn Fn(&Snapshot, TerminalSize, &Path) -> Result<(u32, u32)> + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinuxTriageTarget {
    pub pane: NonZeroU64,
    pub connection_generation: NonZeroU64,
}

pub fn validate_linux_triage_targets(targets: &[LinuxTriageTarget]) -> Result<()> {
    ensure!(
        (2..=4).contains(&targets.len()),
        "Choose two to four SSH panes for Linux triage"
    );
    let mut panes = BTreeSet::new();
    ensure!(
        targets.iter().all(|target| panes.insert(target.pane)),
        "Choose distinct SSH pane IDs for Linux triage"
    );
    Ok(())
}

pub fn validate_linux_triage_endpoints<'a>(
    plans: impl IntoIterator<Item = &'a crate::ssh::TriagePlan>,
) -> Result<()> {
    let mut endpoints = BTreeSet::new();
    ensure!(
        plans.into_iter().all(|plan| endpoints.insert((
            plan.host.to_ascii_lowercase(),
            plan.user.as_str(),
            plan.port
        ))),
        "Choose distinct SSH endpoints for Linux triage"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockerPeakEvidenceSource {
    Logs,
    Events,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerPeakEvidenceRequest {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub before: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<PathBuf>,
    pub before_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_id: Option<String>,
    pub metric: crate::ssh::health::saved::docker_usage::Sort,
    pub maximum: u64,
    pub source: DockerPeakEvidenceSource,
    pub output_file: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerUsageRepeatRequest {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub baseline: PathBuf,
    pub budgets: Vec<crate::ssh::health::saved::docker_usage::Budget>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub match_replacements_by_name: bool,
    pub output_file: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchJournalComparison {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_pane: Option<NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_connection_generation: Option<NonZeroU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_comparison: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<PathBuf>,
    pub before_round: NonZeroUsize,
    pub after_round: NonZeroUsize,
    #[serde(
        default,
        skip_serializing_if = "crate::ssh::health::group::watch::JournalWindow::is_default"
    )]
    pub window_seconds: crate::ssh::health::group::watch::JournalWindow,
    pub source: crate::ssh::health::log_snapshot::capture::JournalChoice,
    #[serde(
        default,
        skip_serializing_if = "crate::ssh::health::JournalSeverity::is_all"
    )]
    pub severity: crate::ssh::health::JournalSeverity,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_source_watches: bool,
    pub output_file: PathBuf,
}

/// A literal remote path or a directory reported by the selected shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum SshShellDirectory {
    Current,
    Command(std::num::NonZeroU64),
    Path(String),
}

impl SshShellDirectory {
    pub fn command(id: &str) -> anyhow::Result<Self> {
        let id = id
            .parse::<std::num::NonZeroU64>()
            .ok()
            .filter(|_| id.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| anyhow::anyhow!("Expected a positive command ID"))?;
        Ok(Self::Command(id))
    }

    pub fn absolute(path: String) -> anyhow::Result<Self> {
        anyhow::ensure!(
            path.starts_with('/'),
            "Expected an absolute remote directory"
        );
        anyhow::ensure!(
            !path.chars().any(char::is_control),
            "Remote directory cannot contain control characters"
        );
        Ok(Self::Path(path))
    }
}

impl TryFrom<String> for SshShellDirectory {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value == "current" {
            Ok(Self::Current)
        } else if let Some(id) = value.strip_prefix("command:") {
            Self::command(id)
        } else {
            Self::absolute(value)
        }
    }
}

impl From<SshShellDirectory> for String {
    fn from(value: SshShellDirectory) -> Self {
        match value {
            SshShellDirectory::Current => "current".into(),
            SshShellDirectory::Command(id) => format!("command:{id}"),
            SshShellDirectory::Path(path) => path,
        }
    }
}

/// Whole-tab layouts for arrange-panes. Balance keeps the existing split tree.
/// Main layouts promote the requested pane without changing keyboard focus.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaneArrangement {
    Grid,
    Columns,
    Rows,
    Balance,
    MainLeft,
    MainTop,
}

/// Existing window destinations accept either the original numeric ID or
/// an explicit name. IDs in replies and requests to the UI remain numeric.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum WindowTarget {
    Id(WindowId),
    Named { name: TabTitle },
}

impl std::str::FromStr for WindowTarget {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        if let Some(name) = value.strip_prefix('@') {
            let name = TabTitle::try_from(name.to_owned()).map_err(anyhow::Error::msg)?;
            return Ok(Self::Named { name });
        }
        value
            .parse::<NonZeroU64>()
            .map(|id| Self::Id(id.get()))
            .context("--window requires a positive integer or @NAME")
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertList {
    pub window_id: WindowTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_text: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_arrival: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

impl AlertList {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.timeout_seconds.is_none_or(|n| (1..=3600).contains(&n)),
            "list-alerts timeout must be 1..=3600 seconds"
        );
        ensure!(
            self.pane.is_none() || self.tab_id.is_none(),
            "choose either --pane or --tab"
        );
        ensure!(
            self.pane != Some(0) && self.tab_id != Some(0),
            "pane and tab IDs must be positive"
        );
        if let Some(query) = &self.filter {
            ensure!(!query.trim().is_empty(), "--filter requires an alert query");
            let max = crate::search::MAX_QUERY_BYTES;
            ensure!(query.len() <= max, "--filter exceeds {max} UTF-8 bytes");
        }
        Ok(())
    }
}

/// Identity from an SSH Health sample. A reviewed process selection and
/// a reviewed thread selection are different scopes, even when PID == TID.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyscallSelection {
    pub connection_generation: std::num::NonZeroU64,
    pub process_start_ticks: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_start_ticks: Option<u64>,
}

impl SyscallSelection {
    pub fn validate(&self, options: &SyscallOptions) -> Result<()> {
        ensure!(
            options.target_pid.is_some(),
            "A sampled process requires --attach-pid"
        );
        ensure!(
            self.thread_start_ticks.is_some() == options.target_tid.is_some(),
            "For a sampled thread, supply both --attach-tid and --thread-start-ticks"
        );
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    SshHealthSnapshot {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        processes: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        process_io: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    RustmushTuiSnapshot {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
    },
    WaitForRustmushTui(WaitForRustmushTui),
    SshDockerUsageSnapshot {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default)]
        scope: crate::ssh::health::saved::docker_usage::Scope,
        #[serde(default)]
        sort: crate::ssh::health::saved::docker_usage::Sort,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    SshDockerUsageRecord {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default)]
        scope: crate::ssh::health::saved::docker_usage::Scope,
        #[serde(default)]
        sort: crate::ssh::health::saved::docker_usage::Sort,
        seconds: u64,
        output_file: PathBuf,
    },
    SshGroupHealthSnapshot {
        window_id: NonZeroU64,
        tab_id: NonZeroU64,
        #[serde(default = "crate::ssh::health::group::default_snapshot_timeout")]
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_roster: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_rollout_roster: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_connected_seconds: Option<u64>,
    },
    GetRetainedSshGroupHealthRolloutSetup {
        window_id: NonZeroU64,
        tab_id: NonZeroU64,
    },
    SshHealthHistory {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    WaitForSshLog(WaitForSshLog),
    WaitForDockerEvent(WaitForDockerEvent),
    WaitForSshHealth(WaitForSshHealth),
    SshHealthLog {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command_id: Option<std::num::NonZeroU64>,
        options: crate::ssh::health::log_snapshot::capture::Options,
        output_file: PathBuf,
    },
    SshHealthOomLog {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        history_file: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds_before_latest_interval: Option<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        original_timestamps: bool,
        output_file: PathBuf,
    },
    SshHealthServiceRuns {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        unit: String,
    },
    SshHealthTimers {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        loaded_only: bool,
    },
    SshHealthTimer {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        unit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        calendar_rule: Option<NonZeroUsize>,
    },
    CompareSshWatchJournals(WatchJournalComparison),
    CompareSshDockerPeakEvidence(DockerPeakEvidenceRequest),
    SshCheckDockerUsageRepeat(DockerUsageRepeatRequest),
    CompareSshServiceRuns {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        unit: String,
        before: String,
        after: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_range: Option<crate::ssh::health::log_snapshot::capture::Bounds>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_range: Option<crate::ssh::health::log_snapshot::capture::Bounds>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_seconds: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_pane: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_unit: Option<String>,
        #[serde(
            default,
            skip_serializing_if = "crate::ssh::health::JournalSeverity::is_all"
        )]
        severity: crate::ssh::health::JournalSeverity,
        output_file: PathBuf,
    },
    SshHealthRecord {
        pane: u64,
        seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oom_evidence_file: Option<PathBuf>,
    },
    SshDescriptorRecord {
        pane: u64,
        process_pid: std::num::NonZeroU32,
        process_start_ticks: u64,
        seconds: u64,
        connection_generation: std::num::NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    SshProcessStorageRecord {
        pane: u64,
        process_pid: std::num::NonZeroU32,
        process_start_ticks: u64,
        seconds: u64,
        connection_generation: std::num::NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    SshProcessThreads {
        pane: u64,
        process_pid: std::num::NonZeroU32,
        process_start_ticks: u64,
        connection_generation: std::num::NonZeroU64,
    },
    SshProcessMemorySnapshot {
        pane: u64,
        process_pid: std::num::NonZeroU32,
        process_start_ticks: u64,
        connection_generation: std::num::NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    SshProcessMemoryRecord {
        pane: u64,
        process_pid: std::num::NonZeroU32,
        process_start_ticks: u64,
        connection_generation: std::num::NonZeroU64,
        seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    LinuxTriage {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream_kib: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    LinuxTriageMany {
        targets: Vec<LinuxTriageTarget>,
        output_directory: PathBuf,
    },
    PreviewCpuProfile {
        pane: u64,
        options: CpuProfileOptions,
    },
    CaptureCpuProfile {
        pane: u64,
        options: CpuProfileOptions,
        connection_generation: std::num::NonZeroU64,
        process_start_ticks: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job_id: Option<String>,
        output_file: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        perf_data_file: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_file: Option<PathBuf>,
    },
    StopCpuProfile {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        job_id: String,
    },
    PreviewCpuCommand {
        pane: u64,
        options: CpuLaunchOptions,
    },
    CaptureCpuCommand {
        pane: u64,
        options: CpuLaunchOptions,
        connection_generation: std::num::NonZeroU64,
        review_id: String,
        job_id: String,
        output_file: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        perf_data_file: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_file: Option<PathBuf>,
    },
    StopCpuCommand {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        job_id: String,
    },
    PreviewPacketCapture {
        pane: u64,
        options: PacketCaptureOptions,
    },
    CheckDiagnosticTools {
        pane: u64,
    },
    ListPacketInterfaces {
        pane: u64,
    },
    PreviewSyscallCapture {
        pane: u64,
        options: SyscallOptions,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<SyscallSelection>,
    },
    CaptureSyscalls {
        pane: u64,
        options: SyscallOptions,
        connection_generation: std::num::NonZeroU64,
        review_id: String,
        job_id: String,
        output_file: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_file: Option<PathBuf>,
    },
    StopSyscallCapture {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        job_id: String,
    },
    CapturePackets {
        pane: u64,
        options: PacketCaptureOptions,
        connection_generation: std::num::NonZeroU64,
        review_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job_id: Option<String>,
        output_file: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_file: Option<PathBuf>,
    },
    StopPacketCapture {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        job_id: String,
    },
    Record {
        pane: u64,
        path: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timed: bool,
    },
    Restart {
        pane: u64,
        exit_token: u64,
    },
    StopSshAttempt {
        pane: u64,
        attempt_token: crate::events::PendingSshAttempt,
    },
    RetrySshNow {
        pane: u64,
        retry_token: crate::events::PendingSshRetry,
    },
    DisconnectSshShell {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
    },
    WaitSshConnected {
        pane: u64,
        #[serde(default)]
        after_generation: u64,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitSshDisconnected {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitPaneExit {
        pane: u64,
        #[serde(default)]
        after_exit_token: u64,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitForActivity {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<crate::events::activity::ActivityKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<crate::events::activity::RequestKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_activity: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitForText {
        pane: u64,
        pattern: String,
        #[serde(default)]
        regex: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_frame: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screenshot_path: Option<PathBuf>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    Events {
        pane: u64,
        #[serde(default)]
        since: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default)]
        timeout_seconds: u64,
    },
    Resize {
        pane: u64,
        cols: usize,
        rows: usize,
    },
    Open {
        profile: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<WindowTarget>,
        cols: Option<usize>,
        rows: Option<usize>,
        #[serde(default)]
        activate: bool,
    },
    ClosePane {
        pane: u64,
    },
    OpenSshShell {
        pane: u64,
        connection_generation: std::num::NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<SshShellDirectory>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<Axis>,
        #[serde(default)]
        activate: bool,
    },
    SplitPane {
        pane: u64,
        profile: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        axis: Axis,
        #[serde(default)]
        activate: bool,
    },
    MovePane {
        pane: u64,
        target_pane: u64,
        direction: Direction,
        #[serde(default)]
        activate: bool,
    },
    MoveTab {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_name: Option<TabTitle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<WindowTarget>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new_window: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        activate: bool,
    },
    FocusPane {
        pane: u64,
    },
    ZoomPane {
        pane: u64,
        zoomed: bool,
    },
    GetTabLayout {
        pane: u64,
    },
    ArrangePanes {
        pane: u64,
        layout: PaneArrangement,
    },
    ApplyWorkspaceLayout {
        pane: u64,
        layout_revision: u64,
        name: String,
        tab_index: usize,
    },
    CopyTabLayout {
        pane: u64,
        layout_revision: u64,
        source_pane: u64,
        source_layout_revision: u64,
    },
    UndoPaneLayout {
        pane: u64,
        layout_revision: u64,
    },
    RedoPaneLayout {
        pane: u64,
        layout_revision: u64,
    },
    RenameWindow {
        window_id: WindowTarget,
        #[serde(deserialize_with = "Option::deserialize")]
        name: Option<TabTitle>,
    },
    RenameTab {
        window_id: WindowTarget,
        tab_id: crate::tabs::TabId,
        #[serde(deserialize_with = "Option::deserialize")]
        name: Option<TabTitle>,
    },
    RenamePane {
        pane: u64,
        #[serde(deserialize_with = "Option::deserialize")]
        name: Option<TabTitle>,
    },
    PinTab {
        window_id: WindowTarget,
        tab_id: crate::tabs::TabId,
        pinned: bool,
    },
    SetTabColor {
        window_id: WindowTarget,
        tab_id: crate::tabs::TabId,
        #[serde(deserialize_with = "Option::deserialize")]
        color: Option<TabColor>,
    },
    ResizeSplit {
        pane: u64,
        target_pane: u64,
        percent: f64,
    },
    Sftp {
        pane: u64,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        operation: crate::sftp::Operation,
    },
    SshGroupFileSnapshot {
        window_id: NonZeroU64,
        tab_id: NonZeroU64,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_addresses: Option<Vec<String>>,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<PathBuf>,
    },
    CompareSftpFolders {
        reference: SftpFolderReference,
        current: SftpFolderSelection,
        #[serde(default)]
        sha256_paths: Vec<String>,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        output_file: PathBuf,
    },
    CheckSftpDeployment {
        reference_file: PathBuf,
        policy_file: PathBuf,
        current: SftpFolderSelection,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_file: Option<PathBuf>,
    },
    CheckSftpDeployments {
        reference_file: PathBuf,
        policy_file: PathBuf,
        targets: Vec<SftpFolderSelection>,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_directory: Option<PathBuf>,
    },
    CheckSshGroupDeployments {
        reference_file: PathBuf,
        policy_file: PathBuf,
        roster: SftpRosterSelection,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report_directory: Option<PathBuf>,
    },
    SaveSftpFolderReference {
        source: SftpFolderSelection,
        #[serde(default)]
        sha256_paths: Vec<String>,
        #[serde(default = "sftp_default_timeout")]
        timeout_seconds: u64,
        output_file: PathBuf,
    },
    ListSftpTransfers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    CancelSftpTransfer {
        transfer_id: crate::sftp::TransferId,
    },
    WaitSftpTransfer {
        transfer_id: crate::sftp::TransferId,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    ListLocalForwards {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
    },
    StartLocalForward {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        local_port: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_port: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    StopLocalForward {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        forward_id: NonZeroU64,
    },
    WaitLocalForward {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        local_port: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    List,
    ListWindows,
    FindWindow {
        name: TabTitle,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_seconds: Option<u64>,
    },
    ListTabs {
        window_id: WindowTarget,
    },
    MarkAlertsRead {
        window_id: WindowTarget,
        arrival_ids: Vec<u64>,
    },
    ListAlerts(AlertList),
    OpenCommandReference {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<WindowId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        platform: Option<String>,
    },
    OpenDiagnostic {
        window_id: WindowId,
        artifact: Artifact,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<crate::ssh::health::log_snapshot::archive::Side>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<std::num::NonZeroUsize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_time: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        compare_with: Vec<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_report: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failing_report: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_report: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_report: Option<PathBuf>,
    },
    ReorderTabs {
        window_id: WindowTarget,
        tab_ids: Vec<crate::tabs::TabId>,
    },
    SetTabPosition {
        window_id: WindowTarget,
        tab_id: crate::tabs::TabId,
        position: TabPosition,
    },
    ListProfiles,
    OpenProfileWindow {
        profile: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_name: Option<TabTitle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cols: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<usize>,
    },
    ListWorkspaces,
    GetWorkspace {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<WindowTarget>,
    },
    RenameWorkspace {
        name: String,
        new_name: String,
    },
    RepairWorkspace {
        window_id: WindowTarget,
        name: String,
        replacements: Vec<WorkspaceProfileReplacement>,
    },
    SaveWorkspace {
        window_id: WindowTarget,
        name: String,
    },
    OpenWorkspace {
        window_id: WindowTarget,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_index: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skip_ssh_commands: bool,
        #[serde(default)]
        activate: bool,
    },
    OpenWorkspaceWindow {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_index: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skip_ssh_commands: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_name: Option<TabTitle>,
    },
    ListSshGroups,
    ListSavedSshGroups {
        window_id: WindowId,
    },
    OpenSshGroup {
        window_id: WindowId,
        name: String,
    },
    OpenSshGroupHealthRolloutSetup {
        window_id: WindowId,
        setup: PathBuf,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    OpenSshGroupHealthWatchRoster {
        window_id: WindowId,
        name: String,
        addresses: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    GetSshGroupRoster {
        window_id: WindowId,
        tab_id: u64,
    },
    WaitSshGroupReady {
        window_id: WindowId,
        tab_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane_ids: Option<Vec<u64>>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    SubmitSshGroupCommand {
        window_id: WindowId,
        tab_id: u64,
        pane_ids: Vec<u64>,
        command: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        canary_pane_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parallel_limit: Option<NonZeroUsize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interval_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_expiry_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_on_failure: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect_output: Option<SshGroupExpectedOutput>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record_output: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record_max_bytes: Option<u64>,
    },
    GetSshGroupRun {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
    },
    GetSshGroupRetryPlan {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
    },
    RetrySshGroupRun {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        pane_ids: Vec<u64>,
    },
    SshGroupQueue {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        action: SshGroupQueueAction,
    },
    InterruptSshGroupCommand {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        pane_id: u64,
    },
    SaveSshGroupReport {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        path: PathBuf,
        #[serde(default)]
        format: SshGroupReportFormat,
        #[serde(default)]
        overwrite: bool,
    },
    WaitSshGroupRun {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitSshGroupApproval {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitSshGroupOutput {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_line: Option<u64>,
        pattern: String,
        #[serde(default)]
        regex: bool,
        #[serde(default)]
        match_case: bool,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    GetSshGroupOutput {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_line: Option<u64>,
        #[serde(default = "default_group_output_limit")]
        limit: usize,
    },
    FollowSshGroupOutput {
        window_id: WindowId,
        tab_id: u64,
        run_id: u64,
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_line: Option<u64>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WorkspaceIdentity,
    WorkspaceWindows {
        key: String,
    },
    SendText {
        pane: u64,
        data_base64: String,
        no_paste: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<std::num::NonZeroU64>,
    },
    GetText {
        pane: u64,
    },
    Inspect {
        pane: u64,
    },
    GetRunningOutput {
        pane: u64,
        start_token: std::num::NonZeroU64,
    },
    WaitRunningOutput {
        pane: u64,
        start_token: std::num::NonZeroU64,
        pattern: String,
        #[serde(default)]
        regex: bool,
        #[serde(default)]
        match_case: bool,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    Playback {
        pane: u64,
        #[serde(default)]
        action: crate::session::ReplayAction,
    },
    ListCommands {
        pane: u64,
        #[serde(default, skip_serializing_if = "CommandStatus::is_all")]
        status: CommandStatus,
    },
    CommandRuns {
        pane: NonZeroU64,
        connection_generation: u64,
        id: NonZeroU64,
    },
    FindCommandOutput(FindCommandOutput),
    CompareCommandOutput(CommandOutputComparison),
    GetCommand {
        pane: u64,
        id: u64,
        connection_generation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<CommandOutputFile>,
    },
    WaitCommand {
        pane: u64,
        after_id: u64,
        connection_generation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<CommandOutputFile>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    WaitCommandCapture {
        pane: u64,
        start_token: std::num::NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_file: Option<CommandOutputFile>,
        #[serde(default = "default_wait_timeout")]
        timeout_seconds: u64,
    },
    InterruptCommand {
        pane: u64,
        start_token: std::num::NonZeroU64,
    },
    FindText {
        pattern: String,
        pane: Option<u64>,
        #[serde(default)]
        all_panes: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        newest_first: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        regex: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        match_case: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_word: bool,
    },
    ComparePaneText(PaneTextComparison),
    SaveText {
        pane: u64,
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<crate::session::TextView>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
        #[serde(default)]
        overwrite: bool,
    },
    Screenshot {
        pane: u64,
        path: PathBuf,
    },
}
fn default_wait_timeout() -> u64 {
    30
}
fn default_group_output_limit() -> usize {
    MAX_SSH_GROUP_OUTPUT_LINES
}
#[derive(Debug)]
pub enum UiRequest {
    SshHealthHistory {
        pane: u64,
        connection_generation: Option<std::num::NonZeroU64>,
        output_file: Option<PathBuf>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    SshHealthRecording {
        pane: u64,
        generation: u64,
        recording: crate::ssh::health::Recording,
        output_file: Option<PathBuf>,
        freeze_history: bool,
        reply: oneshot::Sender<Result<HealthRecordingResult, String>>,
    },
    ListSftpTransfers {
        pane: Option<u64>,
        reply: oneshot::Sender<Result<Vec<SftpTransferStatus>, String>>,
    },
    CancelSftpTransfer {
        transfer_id: crate::sftp::TransferId,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    LocalForward {
        pane: u64,
        connection_generation: Option<NonZeroU64>,
        operation: LocalForwardOperation,
        reply: oneshot::Sender<Result<LocalForwardReply, String>>,
    },
    ListSshGroups {
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ListSavedSshGroups {
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ListProfiles {
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenProfileWindow {
        profile: String,
        window_name: Option<TabTitle>,
        directory: Option<String>,
        grid: Option<(usize, usize)>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenSshGroup {
        name: String,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenSshGroupHealthProfiles {
        launch: Box<SshGroupHealthLaunch>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    SaveWorkspace {
        name: String,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    CheckWorkspaceProfiles {
        names: Vec<String>,
        reply: oneshot::Sender<Result<Vec<String>, String>>,
    },
    RepairWorkspace {
        name: String,
        replacements: BTreeMap<String, String>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    TabOrder {
        order: TabOrder,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenCommandReference {
        query: String,
        platform: Option<Platform>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenDiagnostic {
        launch: DiagnosticLaunch,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    TabAppearance {
        tab_id: crate::tabs::TabId,
        change: TabAppearanceChange,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenWorkspace {
        name: String,
        selection: crate::workspace::WorkspaceSelection,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenWorkspaceWindow {
        name: String,
        selection: crate::workspace::WorkspaceSelection,
        window_name: Option<TabTitle>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    GetSshGroupRoster {
        tab_id: u64,
        readiness: Option<SshGroupReadiness>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    PrepareSshGroupFileSnapshot {
        tab_id: u64,
        path: String,
        reply: oneshot::Sender<Result<GroupFileCapture, String>>,
    },
    GetSftpDeploymentRoster {
        tab_id: u64,
        reply: oneshot::Sender<Result<SftpRosterSnapshot, String>>,
    },
    GetSshGroupHealthPlan {
        tab_id: u64,
        reply: oneshot::Sender<Result<crate::ssh::health::group::SnapshotPlan, String>>,
    },
    GetRetainedSshGroupHealthRolloutSetup {
        tab_id: u64,
        reply: oneshot::Sender<Result<RetainedGroupRollout, String>>,
    },
    SubmitSshGroupCommand {
        tab_id: u64,
        pane_ids: Vec<u64>,
        command: String,
        options: Box<SshGroupCommandOptions>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    GetSshGroupRun {
        tab_id: u64,
        run_id: u64,
        wait_for: Option<SshGroupRunWait>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    GetSshGroupRetryPlan {
        tab_id: u64,
        run_id: u64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    RetrySshGroupRun {
        tab_id: u64,
        run_id: u64,
        pane_ids: Vec<u64>,
        reply: oneshot::Sender<Result<u64, String>>,
    },
    SshGroupQueue {
        tab_id: u64,
        run_id: u64,
        action: SshGroupQueueAction,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    InterruptSshGroupCommand {
        tab_id: u64,
        run_id: u64,
        pane_id: u64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    CaptureSshGroupReport {
        tab_id: u64,
        run_id: u64,
        format: SshGroupReportFormat,
        reply: oneshot::Sender<Result<SshGroupReportWriter, String>>,
    },
    ReadSshGroupOutput {
        tab_id: u64,
        run_id: u64,
        pane: Option<u64>,
        follow: bool,
        reply: oneshot::Sender<Result<SshGroupOutput, String>>,
    },
    Open {
        profile: String,
        directory: Option<String>,
        cols: Option<usize>,
        rows: Option<usize>,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ClosePane {
        pane: u64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    OpenSshShell {
        pane: u64,
        connection_generation: u64,
        directory: Option<SshShellDirectory>,
        axis: Option<Axis>,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    SplitPane {
        pane: u64,
        profile: String,
        directory: Option<String>,
        axis: Axis,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    MovePane {
        pane: u64,
        target_pane: u64,
        direction: Direction,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    MoveTab {
        pane: u64,
        window_name: Option<TabTitle>,
        window_id: Option<WindowId>,
        activate: bool,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    SelectPaneView {
        pane: u64,
        zoom: Option<bool>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    GetTabLayout {
        pane: u64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ArrangePanes {
        pane: u64,
        layout: PaneArrangement,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ApplyWorkspaceLayout {
        pane: u64,
        layout_revision: u64,
        name: String,
        tab_index: usize,
        dividers: crate::tabs::SavedDividers,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    CopyTabLayout {
        pane: u64,
        layout_revision: u64,
        source_pane: u64,
        source_layout_revision: u64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    RestorePaneLayout {
        pane: u64,
        layout_revision: u64,
        direction: LayoutDirection,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    RenameWindow {
        name: Option<TabTitle>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    RenameTab {
        tab_id: crate::tabs::TabId,
        name: Option<TabTitle>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    RenamePane {
        pane: u64,
        name: Option<TabTitle>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ResizeSplit {
        pane: u64,
        target_pane: u64,
        percent: f64,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    Resize {
        pane: u64,
        cols: usize,
        rows: usize,
        reply: oneshot::Sender<Result<Value, String>>,
    },
}
impl UiRequest {
    pub fn fail(self, message: &str) {
        let reply = match self {
            Self::Open { reply, .. }
            | Self::ClosePane { reply, .. }
            | Self::OpenSshShell { reply, .. }
            | Self::SplitPane { reply, .. }
            | Self::MovePane { reply, .. }
            | Self::MoveTab { reply, .. }
            | Self::SelectPaneView { reply, .. }
            | Self::ArrangePanes { reply, .. }
            | Self::ApplyWorkspaceLayout { reply, .. }
            | Self::CopyTabLayout { reply, .. }
            | Self::RestorePaneLayout { reply, .. }
            | Self::GetTabLayout { reply, .. }
            | Self::RenameWindow { reply, .. }
            | Self::RenameTab { reply, .. }
            | Self::RenamePane { reply, .. }
            | Self::ResizeSplit { reply, .. }
            | Self::Resize { reply, .. }
            | Self::CancelSftpTransfer { reply, .. }
            | Self::ListSshGroups { reply }
            | Self::ListSavedSshGroups { reply }
            | Self::ListProfiles { reply }
            | Self::OpenProfileWindow { reply, .. }
            | Self::OpenSshGroup { reply, .. }
            | Self::OpenSshGroupHealthProfiles { reply, .. }
            | Self::SaveWorkspace { reply, .. }
            | Self::RepairWorkspace { reply, .. }
            | Self::TabOrder { reply, .. }
            | Self::OpenCommandReference { reply, .. }
            | Self::OpenDiagnostic { reply, .. }
            | Self::SshHealthHistory { reply, .. }
            | Self::TabAppearance { reply, .. }
            | Self::OpenWorkspace { reply, .. }
            | Self::OpenWorkspaceWindow { reply, .. }
            | Self::GetSshGroupRoster { reply, .. }
            | Self::SubmitSshGroupCommand { reply, .. }
            | Self::GetSshGroupRun { reply, .. }
            | Self::GetSshGroupRetryPlan { reply, .. }
            | Self::SshGroupQueue { reply, .. }
            | Self::InterruptSshGroupCommand { reply, .. } => reply,
            Self::ListSftpTransfers { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::LocalForward { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::SshHealthRecording { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::CheckWorkspaceProfiles { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::PrepareSshGroupFileSnapshot { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::GetSftpDeploymentRoster { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::GetSshGroupHealthPlan { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::GetRetainedSshGroupHealthRolloutSetup { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::ReadSshGroupOutput { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::RetrySshGroupRun { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
            Self::CaptureSshGroupReport { reply, .. } => {
                let _ = reply.send(Err(message.into()));
                return;
            }
        };
        let _ = reply.send(Err(message.into()));
    }

    fn routed_pane(&self) -> Option<u64> {
        match self {
            Self::Resize { pane, .. }
            | Self::ClosePane { pane, .. }
            | Self::OpenSshShell { pane, .. }
            | Self::SplitPane { pane, .. }
            | Self::MovePane { pane, .. }
            | Self::MoveTab { pane, .. }
            | Self::SelectPaneView { pane, .. }
            | Self::ArrangePanes { pane, .. }
            | Self::ApplyWorkspaceLayout { pane, .. }
            | Self::CopyTabLayout { pane, .. }
            | Self::RestorePaneLayout { pane, .. }
            | Self::GetTabLayout { pane, .. }
            | Self::LocalForward { pane, .. }
            | Self::SshHealthHistory { pane, .. }
            | Self::SshHealthRecording { pane, .. }
            | Self::RenamePane { pane, .. }
            | Self::ResizeSplit { pane, .. } => Some(*pane),
            Self::CancelSftpTransfer { transfer_id, .. } => Some(transfer_id.pane),
            _ => None,
        }
    }

    fn pane_reply_closed(&self) -> bool {
        if let Self::SshHealthRecording { reply, .. } = self {
            return reply.is_closed();
        }
        if let Self::LocalForward { reply, .. } = self {
            return reply.is_closed();
        }
        matches!(self,
            Self::Resize { reply, .. }
            | Self::ClosePane { reply, .. }
            | Self::OpenSshShell { reply, .. }
            | Self::SplitPane { reply, .. }
            | Self::MovePane { reply, .. }
            | Self::MoveTab { reply, .. }
            | Self::SelectPaneView { reply, .. }
            | Self::ArrangePanes { reply, .. }
            | Self::ApplyWorkspaceLayout { reply, .. }
            | Self::CopyTabLayout { reply, .. }
            | Self::RestorePaneLayout { reply, .. }
            | Self::GetTabLayout { reply, .. }
            | Self::SshHealthHistory { reply, .. }
            | Self::RenamePane { reply, .. }
            | Self::ResizeSplit { reply, .. }
            | Self::CancelSftpTransfer { reply, .. }
            if reply.is_closed()
        )
    }
}

#[derive(Debug)]
pub struct HealthRecordingResult {
    pub receipt: Value,
    pub frozen_history: Option<Vec<u8>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged, expecting = "a positive position, first or last")]
pub enum TabPosition {
    Number(std::num::NonZeroUsize),
    Edge(TabEdge),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabEdge {
    First,
    Last,
}

impl std::str::FromStr for TabPosition {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "first" => Ok(Self::Edge(TabEdge::First)),
            "last" => Ok(Self::Edge(TabEdge::Last)),
            _ => value
                .parse()
                .map(Self::Number)
                .context("--position requires a positive integer, first or last"),
        }
    }
}

#[derive(Debug)]
pub enum TabOrder {
    List,
    Reorder(Vec<crate::tabs::TabId>),
    Place(crate::tabs::TabId, TabPosition),
}

#[derive(Debug)]
pub enum TabAppearanceChange {
    Pin(bool),
    Color(Option<TabColor>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceProfileReplacement {
    pub missing: String,
    pub replacement: String,
}

pub fn workspace_profile_replacements(
    pairs: &[WorkspaceProfileReplacement],
) -> Result<BTreeMap<String, String>> {
    ensure!(
        !pairs.is_empty(),
        "provide at least one SSH profile replacement"
    );
    let mut replacements = BTreeMap::new();
    for pair in pairs {
        ensure!(
            !pair.missing.trim().is_empty() && !pair.replacement.trim().is_empty(),
            "provide both SSH profile names"
        );
        ensure!(
            pair.missing != pair.replacement,
            "choose a different replacement SSH profile"
        );
        ensure!(
            replacements
                .insert(pair.missing.clone(), pair.replacement.clone())
                .is_none(),
            "provide only one replacement for SSH profile {}",
            pair.missing
        );
    }
    Ok(replacements)
}

pub use ssh_groups::{
    MAX_SSH_GROUP_RECORDING_BYTES, MIN_SSH_GROUP_RECORDING_BYTES, SshGroupCommandOptions,
    SshGroupDispatchOverrides, SshGroupExpectedOutput, SshGroupOutput, SshGroupQueueAction,
    SshGroupReadiness, SshGroupReportFormat, SshGroupReportWriter, SshGroupRunWait,
};
pub use ssh_groups::{
    validate_group_panes, validate_group_submission, validate_ssh_group_recording,
};
type UiHandler = Arc<dyn Fn(UiRequest) + Send + Sync>;
fn sftp_default_timeout() -> u64 {
    crate::sftp::DEFAULT_TIMEOUT
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    pub version: u32,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
impl Reply {
    pub fn from_result(result: Result<Value>) -> Self {
        match result {
            Ok(value) => Self {
                version: VERSION,
                ok: true,
                result: Some(value),
                error: None,
            },
            Err(error) => Self {
                version: VERSION,
                ok: false,
                result: None,
                error: Some(format!("{error:#}")),
            },
        }
    }
}

// Omit the object until the first loss and the recovery time until a
// successful replacement login. Consumers never have to reconstruct a
// wall-clock timestamp from a duration or a potentially truncated journal.
fn add_ssh_interruption(reply: &mut Value, gap: Option<crate::events::SshInterruption>) {
    let Some(gap) = gap else { return };
    let mut state = json!({
        "count": gap.count,
        "connection_generation": gap.connection_generation,
        "started_unix_ms": gap.started_unix_ms,
        "in_progress": gap.in_progress(),
        "elapsed_ms": gap.elapsed_ms(),
    });
    if let Some(time) = gap.restored_unix_ms() {
        state["restored_unix_ms"] = time.into();
    }
    reply["ssh_interruption"] = state;
}

#[derive(Clone)]
pub struct Pane {
    pub read_only: bool,
    pub id: u64,
    pub tab_id: u64,
    pub tab_title: Option<String>,
    pub pane_name: Option<String>,
    pub label: String,
    pub active: bool,
    pub visible: bool,
    pub input: mpsc::UnboundedSender<Command>,
    pub capture: Option<CapturePng>,
}
impl Registry {
    async fn tab_appearance(
        &self,
        window_id: WindowId,
        tab_id: crate::tabs::TabId,
        change: TabAppearanceChange,
    ) -> Result<Value> {
        let ui = self.window_ui(window_id)?;
        let (reply, response) = oneshot::channel();
        ui(UiRequest::TabAppearance {
            tab_id,
            change,
            reply,
        });
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("tab appearance request timed out; use list-tabs to check the tab")?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    async fn tab_order(&self, window_id: WindowId, order: TabOrder) -> Result<Value> {
        let ui = self.window_ui(window_id)?;
        let (reply, response) = oneshot::channel();
        ui(UiRequest::TabOrder { order, reply });
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("tab order request timed out; use list-tabs to check the current order")?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    async fn select_pane_view(&self, pane: u64, zoom: Option<bool>) -> Result<Value> {
        let (reply, response) = oneshot::channel();
        self.post_pane_request(pane, UiRequest::SelectPaneView { pane, zoom, reply });
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("pane selection timed out; use list to check visibility")?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    async fn apply_workspace_layout(
        &self,
        pane: u64,
        layout_revision: u64,
        name: String,
        tab_index: usize,
    ) -> Result<Value> {
        ensure!(pane > 0, "pane ID must be positive");
        ensure!(layout_revision > 0, "layout revision must be positive");
        ensure!(
            tab_index < crate::workspace::MAX_WORKSPACE_TABS,
            "invalid saved tab index"
        );
        crate::workspace::validate_name(&name)?;

        // The blocking task only reads the catalog. If the caller times out
        // while it is reading, no edit is posted to the owning window.
        let (name, dividers) = tokio::task::spawn_blocking(move || -> Result<_> {
            let saved = crate::workspace::WorkspaceStore::open()?.entry(&name)?;
            let tab = saved
                .layout
                .tabs
                .get(tab_index)
                .with_context(|| format!("No saved tab at index {tab_index}"))?;
            let dividers = crate::tabs::SavedDividers::from_saved(&tab.layout)
                .context("Choose a saved split tab with the same number of panes")?;
            Ok((name, dividers))
        })
        .await??;
        let (reply, response) = oneshot::channel();
        self.post_pane_request(
            pane,
            UiRequest::ApplyWorkspaceLayout {
                pane,
                layout_revision,
                name,
                tab_index,
                dividers,
                reply,
            },
        );
        response
            .await
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    async fn restore_pane_layout(
        &self,
        pane: u64,
        layout_revision: u64,
        direction: LayoutDirection,
    ) -> Result<Value> {
        ensure!(pane > 0, "pane ID must be positive");
        ensure!(layout_revision > 0, "layout revision must be positive");
        let (reply, response) = oneshot::channel();
        self.post_pane_request(
            pane,
            UiRequest::RestorePaneLayout {
                pane,
                layout_revision,
                direction,
                reply,
            },
        );
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context(match direction {
                LayoutDirection::Undo => {
                    "undo-pane-layout timed out. Use get-tab-layout to check the result"
                }
                LayoutDirection::Redo => {
                    "redo-pane-layout timed out. Use get-tab-layout to check the result"
                }
            })?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)
    }

    async fn pane_events(pane: &Pane) -> Result<crate::events::Events> {
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::Events(reply))
            .context("pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("pane did not respond")?
            .context("pane is closed")
    }

    async fn live_frames(pane: &Pane) -> Result<crate::terminal::FrameStore> {
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::Frames(reply))
            .context("pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("pane frame request timed out")?
            .context("pane is closed")
    }

    async fn capture(pane: &Pane) -> Result<(Snapshot, TerminalSize)> {
        let (tx, rx) = oneshot::channel();
        pane.input
            .send(Command::Capture(tx))
            .context("pane is closed")?;
        tokio::time::timeout(TIMEOUT, rx)
            .await
            .context("pane capture timed out")?
            .context("pane is closed")
    }

    async fn describe_pane(pane: &Pane) -> Result<PaneDescription> {
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::DescribePane(reply))
            .context("pane is closed")?;
        tokio::time::timeout(TIMEOUT, response)
            .await
            .context("pane description timed out")?
            .context("pane is closed")
    }

    /// Routes a control request into a boxed domain-specific handler so callers
    /// and unoptimized coverage builds do not place a single giant future or
    /// match-arm stack frame across all request variants on the thread stack.
    pub fn execute<'a>(
        &'a self,
        request: Request,
        capture_png: CapturePng,
    ) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>> {
        match request {
            request @ (Request::Record { .. }
            | Request::Open { .. }
            | Request::ClosePane { .. }
            | Request::OpenSshShell { .. }
            | Request::SplitPane { .. }
            | Request::MovePane { .. }
            | Request::MoveTab { .. }
            | Request::FocusPane { .. }
            | Request::ZoomPane { .. }
            | Request::GetTabLayout { .. }
            | Request::CopyTabLayout { .. }
            | Request::ApplyWorkspaceLayout { .. }
            | Request::ArrangePanes { .. }
            | Request::UndoPaneLayout { .. }
            | Request::RedoPaneLayout { .. }
            | Request::RenameWindow { .. }
            | Request::RenameTab { .. }
            | Request::RenamePane { .. }
            | Request::PinTab { .. }
            | Request::SetTabColor { .. }
            | Request::ResizeSplit { .. }
            | Request::Resize { .. }
            | Request::Restart { .. }
            | Request::StopSshAttempt { .. }
            | Request::RetrySshNow { .. }
            | Request::DisconnectSshShell { .. }
            | Request::WaitSshConnected { .. }
            | Request::WaitSshDisconnected { .. }
            | Request::WaitPaneExit { .. }
            | Request::Events { .. }
            | Request::WaitForActivity { .. }
            | Request::WaitForText { .. }) => {
                Box::pin(self.execute_pane_layout_and_waits(request, capture_png))
            }
            request @ (Request::SshHealthSnapshot { .. }
            | Request::RustmushTuiSnapshot { .. }
            | Request::WaitForRustmushTui(_)
            | Request::SshDockerUsageSnapshot { .. }
            | Request::SshGroupHealthSnapshot { .. }
            | Request::GetRetainedSshGroupHealthRolloutSetup { .. }
            | Request::SshDockerUsageRecord { .. }
            | Request::SshHealthHistory { .. }
            | Request::WaitForSshLog(_)
            | Request::WaitForDockerEvent(_)
            | Request::WaitForSshHealth(_)
            | Request::SshHealthLog { .. }
            | Request::SshHealthOomLog { .. }
            | Request::SshHealthServiceRuns { .. }
            | Request::SshHealthTimers { .. }
            | Request::SshHealthTimer { .. }) => {
                Box::pin(self.execute_ssh_health_snapshots(request))
            }
            request @ (Request::CompareSshWatchJournals(_)
            | Request::CompareSshDockerPeakEvidence(_)
            | Request::SshCheckDockerUsageRepeat(_)
            | Request::CompareSshServiceRuns { .. }
            | Request::SshHealthRecord { .. }
            | Request::SshDescriptorRecord { .. }
            | Request::SshProcessStorageRecord { .. }
            | Request::SshProcessThreads { .. }
            | Request::SshProcessMemorySnapshot { .. }
            | Request::SshProcessMemoryRecord { .. }) => {
                Box::pin(self.execute_ssh_health_records(request))
            }
            request @ (Request::LinuxTriage { .. }
            | Request::LinuxTriageMany { .. }
            | Request::PreviewCpuProfile { .. }
            | Request::PreviewCpuCommand { .. }
            | Request::PreviewPacketCapture { .. }
            | Request::CheckDiagnosticTools { .. }
            | Request::ListPacketInterfaces { .. }
            | Request::PreviewSyscallCapture { .. }
            | Request::CaptureSyscalls { .. }
            | Request::StopSyscallCapture { .. }
            | Request::CapturePackets { .. }
            | Request::StopPacketCapture { .. }
            | Request::CaptureCpuProfile { .. }
            | Request::StopCpuProfile { .. }
            | Request::CaptureCpuCommand { .. }
            | Request::StopCpuCommand { .. }) => {
                Box::pin(self.execute_triage_and_diagnostics(request))
            }
            request @ (Request::Sftp { .. }
            | Request::CompareSftpFolders { .. }
            | Request::CheckSftpDeployment { .. }
            | Request::CheckSftpDeployments { .. }
            | Request::SshGroupFileSnapshot { .. }
            | Request::CheckSshGroupDeployments { .. }
            | Request::SaveSftpFolderReference { .. }
            | Request::ListSftpTransfers { .. }
            | Request::CancelSftpTransfer { .. }
            | Request::WaitSftpTransfer { .. }
            | Request::ListLocalForwards { .. }
            | Request::StartLocalForward { .. }
            | Request::StopLocalForward { .. }
            | Request::WaitLocalForward { .. }
            | Request::WorkspaceIdentity
            | Request::WorkspaceWindows { .. }
            | Request::ListSshGroups
            | Request::ListSavedSshGroups { .. }
            | Request::OpenSshGroup { .. }
            | Request::OpenSshGroupHealthRolloutSetup { .. }
            | Request::OpenSshGroupHealthWatchRoster { .. }
            | Request::GetSshGroupRoster { .. }
            | Request::WaitSshGroupReady { .. }
            | Request::GetSshGroupRun { .. }
            | Request::GetSshGroupRetryPlan { .. }
            | Request::RetrySshGroupRun { .. }
            | Request::SshGroupQueue { .. }
            | Request::InterruptSshGroupCommand { .. }
            | Request::SaveSshGroupReport { .. }
            | Request::SubmitSshGroupCommand { .. }
            | Request::WaitSshGroupRun { .. }
            | Request::WaitSshGroupApproval { .. }
            | Request::WaitSshGroupOutput { .. }
            | Request::GetSshGroupOutput { .. }
            | Request::FollowSshGroupOutput { .. }) => {
                Box::pin(self.execute_sftp_forwards_and_groups(request))
            }
            request @ (Request::ListWindows
            | Request::FindWindow { .. }
            | Request::ListTabs { .. }
            | Request::MarkAlertsRead { .. }
            | Request::ListAlerts(_)
            | Request::OpenCommandReference { .. }
            | Request::OpenDiagnostic { .. }
            | Request::ReorderTabs { .. }
            | Request::SetTabPosition { .. }
            | Request::ListProfiles
            | Request::OpenProfileWindow { .. }
            | Request::ListWorkspaces
            | Request::GetWorkspace { .. }
            | Request::RenameWorkspace { .. }
            | Request::RepairWorkspace { .. }
            | Request::SaveWorkspace { .. }
            | Request::OpenWorkspace { .. }
            | Request::OpenWorkspaceWindow { .. }
            | Request::List) => Box::pin(self.execute_windows_and_workspaces(request)),
            request @ (Request::SendText { .. }
            | Request::FindText { .. }
            | Request::ListCommands { .. }
            | Request::CommandRuns { .. }
            | Request::FindCommandOutput(_)
            | Request::CompareCommandOutput(_)
            | Request::GetRunningOutput { .. }
            | Request::WaitRunningOutput { .. }
            | Request::GetCommand { .. }
            | Request::WaitCommand { .. }
            | Request::WaitCommandCapture { .. }
            | Request::InterruptCommand { .. }
            | Request::Playback { .. }
            | Request::Inspect { .. }
            | Request::GetText { .. }
            | Request::ComparePaneText(_)
            | Request::SaveText { .. }
            | Request::Screenshot { .. }) => {
                Box::pin(self.execute_commands_and_capture(request, capture_png))
            }
        }
    }

    async fn execute_pane_layout_and_waits(
        &self,
        request: Request,
        capture_png: CapturePng,
    ) -> Result<Value> {
        match request {
            Request::Record { pane, path, timed } => {
                ensure!(
                    !timed || path.is_some(),
                    "timed recording requires a destination path"
                );
                ensure!(
                    path.as_ref().is_none_or(|p| p.is_absolute()),
                    "recording path must be absolute"
                );
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::Record { path, timed, reply })
                    .context("pane is closed")?;
                tokio::time::timeout(TIMEOUT, response)
                    .await??
                    .map_err(anyhow::Error::msg)
            }
            Request::Open {
                profile,
                directory,
                window_id,
                cols,
                rows,
                activate,
            } => {
                validate_grid(cols.unwrap_or(120), rows.unwrap_or(32))?;
                let ui = match window_id {
                    Some(id) => self.window_ui(self.target_id(id)?)?,
                    None => self.active_ui()?,
                };
                let (reply, response) = oneshot::channel();
                ui(UiRequest::Open {
                    profile,
                    directory,
                    cols,
                    rows,
                    activate,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("open timed out; tab may have been created")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::ClosePane { pane } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(pane, UiRequest::ClosePane { pane, reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("close-pane timed out. Use list to check whether the pane closed")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::OpenSshShell {
                pane,
                connection_generation,
                directory,
                axis,
                activate,
            } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::OpenSshShell {
                        pane,
                        connection_generation: connection_generation.get(),
                        directory,
                        axis,
                        activate,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context(
                        "open-ssh-shell timed out. Use list to check whether the shell was created",
                    )?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::SplitPane {
                pane,
                profile,
                directory,
                axis,
                activate,
            } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::SplitPane {
                        pane,
                        profile,
                        directory,
                        axis,
                        activate,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("split-pane timed out; the split may have been created")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::MovePane {
                pane,
                target_pane,
                direction,
                activate,
            } => {
                ensure!(pane != target_pane, "choose a different target pane");
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::MovePane {
                        pane,
                        target_pane,
                        direction,
                        activate,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT + Duration::from_secs(2), response)
                    .await
                    .context("move-pane timed out; use list to check the pane's location")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::MoveTab {
                pane,
                window_name,
                window_id,
                new_window,
                activate,
            } => {
                ensure!(
                    window_name.is_none() || new_window,
                    "window_name requires a new window"
                );
                ensure!(
                    new_window != window_id.is_some(),
                    "provide a destination window or request a new window"
                );
                ensure!(
                    !new_window || !activate,
                    "a new window already selects the moved tab"
                );
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::MoveTab {
                        pane,
                        window_name,
                        window_id: window_id.map(|target| self.target_id(target)).transpose()?,
                        activate,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT + Duration::from_secs(2), response)
                    .await
                    .context("move-tab timed out; use list to check the tab's location")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::FocusPane { pane } => self.select_pane_view(pane, None).await,
            Request::ZoomPane { pane, zoomed } => self.select_pane_view(pane, Some(zoomed)).await,
            Request::GetTabLayout { pane } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(pane, UiRequest::GetTabLayout { pane, reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("reading the tab layout timed out")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::CopyTabLayout {
                pane,
                layout_revision,
                source_pane,
                source_layout_revision,
            } => {
                ensure!(
                    pane > 0 && source_pane > 0,
                    "Both pane IDs must be positive"
                );
                ensure!(pane != source_pane, "Choose panes in different tabs");
                ensure!(
                    layout_revision > 0 && source_layout_revision > 0,
                    "Both layout revisions must be positive"
                );
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::CopyTabLayout {
                        pane,
                        layout_revision,
                        source_pane,
                        source_layout_revision,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("copy-tab-layout timed out. Use get-tab-layout to check the result")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::ApplyWorkspaceLayout {
                pane,
                layout_revision,
                name,
                tab_index,
            } => tokio::time::timeout(
                TIMEOUT,
                self.apply_workspace_layout(pane, layout_revision, name, tab_index),
            )
            .await
            .context("apply-workspace-layout timed out. Use get-tab-layout to check the result")?,
            Request::ArrangePanes { pane, layout } => {
                ensure!(pane > 0, "pane ID must be positive");
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::ArrangePanes {
                        pane,
                        layout,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("arrange-panes timed out. Use get-tab-layout to check the result")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::UndoPaneLayout {
                pane,
                layout_revision,
            } => {
                self.restore_pane_layout(pane, layout_revision, LayoutDirection::Undo)
                    .await
            }
            Request::RedoPaneLayout {
                pane,
                layout_revision,
            } => {
                self.restore_pane_layout(pane, layout_revision, LayoutDirection::Redo)
                    .await
            }
            Request::RenameWindow { window_id, name } => {
                let ui = self.window_ui(self.target_id(window_id)?)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::RenameWindow { name, reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("rename-window timed out; use list-windows to check the window name")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::RenameTab {
                window_id,
                tab_id,
                name,
            } => {
                let ui = self.window_ui(self.target_id(window_id)?)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::RenameTab {
                    tab_id,
                    name,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("rename-tab timed out; use list-tabs to check the tab name")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::RenamePane { pane, name } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(pane, UiRequest::RenamePane { pane, name, reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("rename-pane timed out; use list to check the pane name")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::PinTab {
                window_id,
                tab_id,
                pinned,
            } => {
                self.tab_appearance(
                    self.target_id(window_id)?,
                    tab_id,
                    TabAppearanceChange::Pin(pinned),
                )
                .await
            }
            Request::SetTabColor {
                window_id,
                tab_id,
                color,
            } => {
                self.tab_appearance(
                    self.target_id(window_id)?,
                    tab_id,
                    TabAppearanceChange::Color(color),
                )
                .await
            }
            Request::ResizeSplit {
                pane,
                target_pane,
                percent,
            } => {
                validate_split_percent(percent)?;
                ensure!(
                    pane != target_pane,
                    "choose two different panes in the same tab"
                );
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::ResizeSplit {
                        pane,
                        target_pane,
                        percent,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("split resize timed out; use get-tab-layout to check its divider")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::Resize { pane, cols, rows } => {
                validate_grid(cols, rows)?;
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    pane,
                    UiRequest::Resize {
                        pane,
                        cols,
                        rows,
                        reply,
                    },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("resize timed out; geometry may have changed")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::Restart { pane, exit_token } => {
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                events.restart_exited(&target.input, exit_token)?;
                Ok(json!({"pane":pane,"exit_token":exit_token,"accepted":true}))
            }
            Request::StopSshAttempt {
                pane,
                attempt_token,
            } => {
                let events = Self::pane_events(&self.pane(pane)?).await?;
                ensure!(
                    events.cancel_ssh_attempt(attempt_token),
                    "SSH attempt is no longer pending in this pane"
                );
                Ok(json!({"pane":pane,"attempt_token":attempt_token,"accepted":true}))
            }
            Request::RetrySshNow { pane, retry_token } => {
                let events = Self::pane_events(&self.pane(pane)?).await?;
                ensure!(
                    events.retry_ssh_now(retry_token),
                    "SSH retry is no longer waiting in this pane"
                );
                Ok(json!({"pane":pane,"retry_token":retry_token,"accepted":true}))
            }
            Request::DisconnectSshShell {
                pane,
                connection_generation,
            } => {
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::DisconnectSshShell {
                        connection: connection_generation.get(),
                        reply,
                    })
                    .context("pane is closed")?;
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("disconnect acknowledgement timed out")?
                    .context("pane is closed")?
                    .map_err(anyhow::Error::msg)?;
                Ok(
                    json!({"pane":pane,"connection_generation":connection_generation,"accepted":true}),
                )
            }
            Request::WaitSshConnected {
                pane,
                after_generation,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let generation = tokio::select! {
                    result = events.wait_ssh_connected(after_generation, deadline) => result?,
                    _ = target.input.closed() => anyhow::bail!("pane is closed"),
                };
                Ok(json!({"pane":pane,"connection_generation":generation}))
            }
            Request::WaitSshDisconnected {
                pane,
                connection_generation,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let (phase, current) = tokio::select! {
                    result = events.wait_ssh_disconnected(connection_generation, deadline) => result?,
                    _ = target.input.closed() => anyhow::bail!("pane is closed"),
                };
                Ok(json!({
                    "pane": pane,
                    "connection_generation": connection_generation,
                    "current_connection_generation": current,
                    "ssh_connection": phase.as_json(),
                }))
            }
            Request::WaitPaneExit {
                pane,
                after_exit_token,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let exit = tokio::select! {
                    result = events.wait_pane_exit(after_exit_token, deadline) => result?,
                    _ = target.input.closed() => anyhow::bail!("pane is closed"),
                };
                let mut result = json!({
                    "pane": pane,
                    "exit_token": exit.exit_token,
                    "restart_token": exit.restart_token,
                });
                if let Some(phase) = exit.ssh_connection {
                    result["ssh_connection"] = phase.as_json();
                }
                Ok(result)
            }
            Request::Events {
                pane,
                since,
                kind,
                timeout_seconds,
            } => {
                ensure!(
                    kind.as_ref().is_none_or(|kind| !kind.is_empty()),
                    "event kind is empty"
                );
                ensure!(
                    timeout_seconds <= 3600,
                    "events timeout must be 0..=3600 seconds"
                );
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                ensure!(
                    since <= events.cursor(),
                    "event cursor is ahead of this pane; check the instance/pane identity"
                );
                let wait =
                    events.wait_kind(since, Duration::from_secs(timeout_seconds), kind.as_deref());
                let journal = tokio::select! {
                    biased;
                    journal = wait => journal,
                    _ = target.input.closed() => anyhow::bail!("pane is closed"),
                };
                let (connection, interruption) = events.connection_with_interruption();
                let mut result =
                    json!({"pane":pane,"journal":journal,"restart_token":connection.restart_token});
                add_ssh_interruption(&mut result, interruption);
                if let Some(phase) = connection.phase {
                    result["ssh_connection"] = phase.as_json();
                }
                if let Some(attempt) = connection.attempt {
                    result["ssh_attempt_token"] = json!(attempt);
                }
                if let Some(retry) = connection.retry {
                    result["ssh_retry_token"] = json!(retry);
                }
                Ok(result)
            }
            Request::WaitForActivity {
                pane,
                state,
                request,
                after_activity,
                connection_generation,
                timeout_seconds,
            } => {
                crate::events::activity::validate_wait(
                    pane,
                    state,
                    request,
                    after_activity,
                    timeout_seconds,
                )?;
                let target = self.pane(pane)?;
                let events = Self::pane_events(&target).await?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let (generation, snapshot) = tokio::select! {
                    result = events.wait_for_activity(state, request, after_activity, connection_generation.map(|n| n.get()), deadline) => result?,
                    _ = target.input.closed() => anyhow::bail!("pane is closed"),
                };
                Ok(json!({
                    "pane": pane,
                    "connection_generation": generation,
                    "activity_id": snapshot.id,
                    "activity": snapshot.report,
                }))
            }
            Request::WaitForText {
                pane,
                pattern,
                regex,
                timeout_seconds,
                connection_generation,
                after_frame,
                screenshot_path,
            } => {
                ensure!(
                    screenshot_path
                        .as_ref()
                        .is_none_or(|path| path.is_absolute()),
                    "screenshot path must be absolute"
                );
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                ensure!(pattern.len() <= 4096, "pattern exceeds 4096 bytes");
                let matcher = if regex {
                    Some(
                        regex::RegexBuilder::new(&pattern)
                            .size_limit(1024 * 1024)
                            .dfa_size_limit(8 * 1024 * 1024)
                            .build()
                            .context("invalid regular expression")?,
                    )
                } else {
                    None
                };
                let target = self.pane(pane)?;
                let expected = connection_generation.map(std::num::NonZeroU64::get);
                let scope = if let Some(generation) = expected {
                    Some((generation, Self::pane_events(&target).await?))
                } else {
                    None
                };
                let frames = Self::live_frames(&target).await?;
                ensure!(
                    after_frame.is_none_or(|baseline| baseline <= frames.load().generation),
                    "frame generation is ahead of this pane; check the instance and pane ID"
                );
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let wait = async {
                    loop {
                        let frame = frames.load();
                        if after_frame.is_none_or(|baseline| frame.generation > baseline)
                            && expected
                                .is_none_or(|generation| frame.connection_generation == generation)
                        {
                            let text = frame
                                .rows
                                .iter()
                                .map(|line| line.as_str().trim_end_matches(' ').to_owned())
                                .collect::<Vec<_>>()
                                .join("\n");
                            if matcher
                                .as_ref()
                                .map_or_else(|| text.contains(&pattern), |r| r.is_match(&text))
                            {
                                return Ok((frame, text));
                            }
                        }
                        ensure!(
                            frames.changed(frame.generation, deadline).await,
                            "wait-for-text timed out without a match"
                        );
                    }
                };
                const STALE: &str =
                    "The pane connection changed or is no longer active; no match was accepted";
                let (frame, text) = if let Some((generation, events)) = scope {
                    let result = tokio::select! {
                        biased;
                        _ = events.terminal_connection_changed(generation) => anyhow::bail!(STALE),
                        _ = target.input.closed() => anyhow::bail!("pane is closed"),
                        result = wait => result?,
                    };
                    ensure!(events.terminal_connection_is(generation), STALE);
                    result
                } else {
                    tokio::select! {
                        biased;
                        result = wait => result?,
                        _ = target.input.closed() => anyhow::bail!("pane is closed"),
                    }
                };
                let mut result = json!({
                    "pane": pane,
                    "matched": true,
                    "generation": frame.generation,
                    "cols": frame.cols,
                    "rows": frame.rows.len(),
                    "text": text,
                });
                if let Some(generation) = expected {
                    result["connection_generation"] = generation.into();
                }
                if let Some(path) = screenshot_path {
                    let (_, capture_png) = self
                        .capture_for(pane, capture_png)
                        .context("matched text but the pane is no longer available for capture")?;
                    let size = frame.size;
                    result["screenshot"] = save_screenshot(capture_png, frame, size, path)
                        .await
                        .context("matched text but failed to save its screenshot")?;
                }
                Ok(result)
            }
            _ => unreachable!("request routed to execute_pane_layout_and_waits"),
        }
    }

    async fn execute_ssh_health_snapshots(&self, request: Request) -> Result<Value> {
        match request {
            Request::SshHealthSnapshot {
                pane,
                connection_generation,
                processes,
                process_io,
                output_file,
            } => {
                use crate::ssh::health::ProcessScope;
                let scope = if process_io {
                    ProcessScope::Storage
                } else {
                    processes.into()
                };
                self.ssh_health_snapshot(pane, connection_generation, scope, output_file)
                    .await
            }
            Request::RustmushTuiSnapshot {
                pane,
                connection_generation,
            } => {
                self.rustmush_tui_snapshot(pane, connection_generation)
                    .await
            }
            Request::SshDockerUsageSnapshot {
                pane,
                connection_generation,
                scope,
                sort,
                output_file,
            } => {
                self.ssh_docker_usage_snapshot(
                    pane,
                    connection_generation,
                    scope,
                    sort,
                    output_file,
                )
                .await
            }
            Request::SshGroupHealthSnapshot {
                window_id,
                tab_id,
                timeout_seconds,
                output_file,
                expected_roster,
                expected_rollout_roster,
                wait_connected_seconds,
            } => {
                self.ssh_group_health_snapshot(
                    window_id.get(),
                    tab_id.get(),
                    timeout_seconds,
                    output_file,
                    triage::GroupHealthScope {
                        expected_roster: expected_roster.as_deref(),
                        expected_rollout_roster: expected_rollout_roster.as_deref(),
                        wait_connected_seconds,
                    },
                )
                .await
            }
            Request::GetRetainedSshGroupHealthRolloutSetup { window_id, tab_id } => {
                self.get_retained_group_rollout(window_id.get(), tab_id.get())
                    .await
            }
            Request::SshDockerUsageRecord {
                pane,
                connection_generation,
                scope,
                sort,
                seconds,
                output_file,
            } => {
                self.ssh_docker_usage_record(
                    pane,
                    connection_generation,
                    scope,
                    sort,
                    seconds,
                    output_file,
                )
                .await
            }
            Request::SshHealthHistory {
                pane,
                connection_generation,
                output_file,
            } => {
                self.ssh_health_history(pane, connection_generation, output_file)
                    .await
            }
            Request::WaitForSshLog(wait) => self.wait_for_ssh_log(wait).await,
            Request::WaitForDockerEvent(wait) => self.wait_for_docker_event(wait).await,
            Request::WaitForSshHealth(wait) => self.wait_for_ssh_health(wait).await,
            Request::WaitForRustmushTui(wait) => self.wait_for_rustmush_tui(wait).await,
            Request::SshHealthLog {
                pane,
                connection_generation,
                command_id,
                options,
                output_file,
            } => {
                self.ssh_health_log(
                    pane,
                    connection_generation,
                    command_id,
                    options,
                    output_file,
                )
                .await
            }
            Request::SshHealthOomLog {
                pane,
                connection_generation,
                history_file,
                seconds_before_latest_interval,
                original_timestamps,
                output_file,
            } => {
                self.ssh_health_oom_log(
                    pane,
                    connection_generation,
                    history_file,
                    seconds_before_latest_interval,
                    original_timestamps,
                    output_file,
                )
                .await
            }
            Request::SshHealthServiceRuns {
                pane,
                connection_generation,
                unit,
            } => {
                self.ssh_health_service_runs(pane, connection_generation, &unit)
                    .await
            }
            Request::SshHealthTimers {
                pane,
                connection_generation,
                loaded_only,
            } => {
                self.ssh_health_timers(pane, connection_generation, loaded_only)
                    .await
            }
            Request::SshHealthTimer {
                pane,
                connection_generation,
                unit,
                calendar_rule,
            } => {
                self.ssh_health_timer(pane, connection_generation, &unit, calendar_rule)
                    .await
            }
            _ => unreachable!("request routed to execute_ssh_health_snapshots"),
        }
    }

    async fn execute_ssh_health_records(&self, request: Request) -> Result<Value> {
        match request {
            Request::CompareSshWatchJournals(request) => {
                self.compare_ssh_watch_journals(request).await
            }
            Request::CompareSshDockerPeakEvidence(request) => {
                self.compare_ssh_docker_peak_evidence(request).await
            }
            Request::SshCheckDockerUsageRepeat(request) => {
                self.ssh_check_docker_usage_repeat(request).await
            }
            Request::CompareSshServiceRuns {
                pane,
                connection_generation,
                unit,
                before,
                after,
                before_range,
                after_range,
                first_seconds,
                after_pane,
                after_connection_generation,
                after_unit,
                severity,
                output_file,
            } => {
                self.compare_ssh_service_runs(
                    [
                        triage::ServiceRunSelection {
                            pane,
                            generation: connection_generation,
                            unit: &unit,
                            invocation: &before,
                            range: before_range,
                        },
                        triage::ServiceRunSelection {
                            pane: after_pane.map_or(pane, std::num::NonZeroU64::get),
                            generation: after_connection_generation,
                            unit: after_unit.as_deref().unwrap_or(&unit),
                            invocation: &after,
                            range: after_range,
                        },
                    ],
                    first_seconds,
                    severity,
                    output_file,
                )
                .await
            }
            Request::SshHealthRecord {
                pane,
                connection_generation,
                seconds,
                output_file,
                oom_evidence_file,
            } => {
                self.ssh_health_record(
                    pane,
                    connection_generation,
                    seconds,
                    output_file,
                    oom_evidence_file,
                )
                .await
            }
            Request::SshDescriptorRecord {
                pane,
                process_pid,
                process_start_ticks,
                seconds,
                connection_generation,
                output_file,
            } => {
                self.ssh_descriptor_record(
                    pane,
                    connection_generation,
                    (process_pid, process_start_ticks),
                    seconds,
                    output_file,
                )
                .await
            }
            Request::SshProcessStorageRecord {
                pane,
                process_pid,
                process_start_ticks,
                seconds,
                connection_generation,
                output_file,
            } => {
                self.ssh_process_storage_record(
                    pane,
                    connection_generation,
                    (process_pid, process_start_ticks),
                    seconds,
                    output_file,
                )
                .await
            }
            Request::SshProcessThreads {
                pane,
                process_pid,
                process_start_ticks,
                connection_generation,
            } => {
                self.ssh_process_threads(
                    pane,
                    connection_generation,
                    (process_pid, process_start_ticks),
                )
                .await
            }
            Request::SshProcessMemorySnapshot {
                pane,
                process_pid,
                process_start_ticks,
                connection_generation,
                output_file,
            } => {
                self.ssh_process_memory_snapshot(
                    pane,
                    connection_generation,
                    (process_pid, process_start_ticks),
                    output_file,
                )
                .await
            }
            Request::SshProcessMemoryRecord {
                pane,
                process_pid,
                process_start_ticks,
                connection_generation,
                seconds,
                output_file,
            } => {
                self.ssh_process_memory_record(
                    pane,
                    connection_generation,
                    (process_pid, process_start_ticks),
                    seconds,
                    output_file,
                )
                .await
            }
            _ => unreachable!("request routed to execute_ssh_health_records"),
        }
    }

    async fn execute_triage_and_diagnostics(&self, request: Request) -> Result<Value> {
        match request {
            Request::LinuxTriage {
                pane,
                stream_kib,
                connection_generation,
                output_file,
            } => {
                self.linux_triage(pane, connection_generation, stream_kib, output_file)
                    .await
            }
            Request::LinuxTriageMany {
                targets,
                output_directory,
            } => Ok(serde_json::to_value(
                self.collect_linux_triage(targets, output_directory).await?,
            )?),
            Request::PreviewCpuProfile { pane, options } => {
                self.preview_cpu_profile(pane, options).await
            }
            Request::PreviewCpuCommand { pane, options } => {
                self.preview_cpu_command(pane, options).await
            }
            Request::PreviewPacketCapture { pane, options } => {
                self.preview_packet_capture(pane, options).await
            }
            Request::CheckDiagnosticTools { pane } => self.check_diagnostic_tools(pane).await,
            Request::ListPacketInterfaces { pane } => self.list_packet_interfaces(pane).await,
            Request::PreviewSyscallCapture {
                pane,
                options,
                selection,
            } => self.preview_syscall_capture(pane, options, selection).await,
            Request::CaptureSyscalls {
                pane,
                options,
                connection_generation,
                review_id,
                job_id,
                output_file,
                report_file,
            } => {
                self.capture_syscalls(
                    pane,
                    options,
                    connection_generation,
                    &review_id,
                    &job_id,
                    triage::CapturePaths {
                        capture: output_file,
                        report: report_file,
                    },
                )
                .await
            }
            Request::StopSyscallCapture {
                pane,
                connection_generation,
                job_id,
            } => {
                self.stop_syscall_capture(pane, connection_generation, &job_id)
                    .await
            }
            Request::CapturePackets {
                pane,
                options,
                connection_generation,
                review_id,
                job_id,
                output_file,
                report_file,
            } => {
                self.capture_packets(
                    pane,
                    options,
                    connection_generation,
                    &review_id,
                    job_id,
                    triage::CapturePaths {
                        capture: output_file,
                        report: report_file,
                    },
                )
                .await
            }
            Request::StopPacketCapture {
                pane,
                connection_generation,
                job_id,
            } => {
                self.stop_packet_capture(pane, connection_generation, &job_id)
                    .await
            }
            Request::CaptureCpuProfile {
                pane,
                options,
                connection_generation,
                process_start_ticks,
                job_id,
                output_file,
                perf_data_file,
                report_file,
            } => {
                self.capture_cpu_profile(
                    pane,
                    options,
                    triage::CpuProfileReview {
                        generation: connection_generation,
                        process_start_ticks,
                        job_id: job_id.as_deref(),
                    },
                    triage::CapturePaths {
                        capture: output_file,
                        report: report_file,
                    },
                    perf_data_file,
                )
                .await
            }
            Request::StopCpuProfile {
                pane,
                connection_generation,
                job_id,
            } => {
                self.stop_cpu_profile(pane, connection_generation, &job_id)
                    .await
            }
            Request::CaptureCpuCommand {
                pane,
                options,
                connection_generation,
                review_id,
                job_id,
                output_file,
                perf_data_file,
                report_file,
            } => {
                self.capture_cpu_command(
                    pane,
                    options,
                    triage::CpuCommandReview {
                        generation: connection_generation,
                        review_id: &review_id,
                        job_id: &job_id,
                    },
                    triage::CapturePaths {
                        capture: output_file,
                        report: report_file,
                    },
                    perf_data_file,
                )
                .await
            }
            Request::StopCpuCommand {
                pane,
                connection_generation,
                job_id,
            } => {
                self.stop_cpu_command(pane, connection_generation, &job_id)
                    .await
            }
            _ => unreachable!("request routed to execute_triage_and_diagnostics"),
        }
    }

    async fn execute_sftp_forwards_and_groups(&self, request: Request) -> Result<Value> {
        match request {
            Request::Sftp {
                pane,
                timeout_seconds,
                operation,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "SFTP timeout must be 1..=3600 seconds"
                );
                let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
                let (reply, response) = oneshot::channel();
                let cancel = CancelTransferOnDrop::default();
                self.pane(pane)?
                    .input
                    .send(Command::Sftp(crate::sftp::Job {
                        expected_generation: None,
                        operation,
                        deadline,
                        reply,
                        progress: None,
                        cancel: Some(cancel.0.clone()),
                    }))
                    .context("pane is closed")?;
                let result = tokio::time::timeout_at(deadline + Duration::from_secs(1), response)
                    .await
                    .context("SFTP timed out; outcome may be unknown, do not blindly retry")?
                    .context("SSH connection closed during SFTP operation")?
                    .map_err(anyhow::Error::msg)?;
                Ok(json!({"pane":pane,"sftp":result}))
            }
            Request::CompareSftpFolders {
                reference,
                current,
                sha256_paths,
                timeout_seconds,
                output_file,
            } => {
                self.compare_sftp_folders(
                    reference,
                    current,
                    sha256_paths,
                    timeout_seconds,
                    output_file,
                )
                .await
            }
            Request::CheckSftpDeployment {
                reference_file,
                policy_file,
                current,
                timeout_seconds,
                report_file,
            } => {
                self.check_sftp_deployment(
                    reference_file,
                    policy_file,
                    current,
                    timeout_seconds,
                    report_file,
                )
                .await
            }
            Request::CheckSftpDeployments {
                reference_file,
                policy_file,
                targets,
                timeout_seconds,
                report_directory,
            } => {
                self.check_sftp_deployments(
                    reference_file,
                    policy_file,
                    targets,
                    timeout_seconds,
                    report_directory,
                )
                .await
            }
            Request::SshGroupFileSnapshot {
                window_id,
                tab_id,
                path,
                expected_addresses,
                timeout_seconds,
                output_file,
            } => {
                self.ssh_group_file_snapshot(
                    window_id.get(),
                    tab_id.get(),
                    path,
                    expected_addresses,
                    timeout_seconds,
                    output_file,
                )
                .await
            }
            Request::CheckSshGroupDeployments {
                reference_file,
                policy_file,
                roster,
                timeout_seconds,
                report_directory,
            } => {
                self.check_ssh_group_deployments(
                    reference_file,
                    policy_file,
                    roster,
                    timeout_seconds,
                    report_directory,
                )
                .await
            }
            Request::SaveSftpFolderReference {
                source,
                sha256_paths,
                timeout_seconds,
                output_file,
            } => {
                self.save_sftp_folder_reference(source, sha256_paths, timeout_seconds, output_file)
                    .await
            }
            Request::ListSftpTransfers { pane } => self.list_sftp_transfers(pane).await,
            Request::CancelSftpTransfer { transfer_id } => {
                let (reply, response) = oneshot::channel();
                self.post_pane_request(
                    transfer_id.pane,
                    UiRequest::CancelSftpTransfer { transfer_id, reply },
                );
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("SFTP cancellation timed out. Check the transfer's current state.")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::WaitSftpTransfer {
                transfer_id,
                timeout_seconds,
            } => self.wait_sftp_transfer(transfer_id, timeout_seconds).await,
            Request::ListLocalForwards {
                pane,
                connection_generation,
            } => {
                self.local_forward(pane, connection_generation, LocalForwardOperation::List)
                    .await
            }
            Request::StartLocalForward {
                pane,
                connection_generation,
                local_port,
                remote_port,
                name,
            } => {
                let operation = match (name, local_port, remote_port) {
                    (Some(name), None, None) => LocalForwardOperation::StartSaved { name },
                    (None, local_port, Some(remote_port)) => LocalForwardOperation::Start {
                        local_port,
                        remote_port,
                    },
                    _ => anyhow::bail!(
                        "Provide a saved forward name or a remote port with an optional Windows port"
                    ),
                };
                self.local_forward(pane, connection_generation, operation)
                    .await
            }
            Request::StopLocalForward {
                pane,
                connection_generation,
                forward_id,
            } => {
                self.local_forward(
                    pane,
                    connection_generation,
                    LocalForwardOperation::Stop { forward_id },
                )
                .await
            }
            Request::WaitLocalForward {
                pane,
                connection_generation,
                local_port,
                name,
                timeout_seconds,
            } => {
                let target = match (name, local_port) {
                    (Some(name), None) => LocalForwardTarget::Name(name),
                    (None, Some(port)) => LocalForwardTarget::Port(port),
                    _ => anyhow::bail!("Provide either a saved forward name or a Windows port"),
                };
                self.local_forward(
                    pane,
                    connection_generation,
                    LocalForwardOperation::Wait {
                        target,
                        timeout_seconds,
                    },
                )
                .await
            }
            Request::WorkspaceIdentity => Ok(json!(self.legacy_workspace())),
            Request::WorkspaceWindows { key } => Ok(json!(self.workspace_windows(&key))),
            Request::ListSshGroups => self.list_ssh_groups().await,
            Request::ListSavedSshGroups { window_id } => {
                self.list_saved_ssh_groups(window_id).await
            }
            Request::OpenSshGroup { window_id, name } => self.open_ssh_group(window_id, name).await,
            Request::OpenSshGroupHealthRolloutSetup {
                window_id,
                setup,
                profiles,
                dry_run,
            } => {
                self.open_ssh_group_rollout(window_id, setup, profiles, dry_run)
                    .await
            }
            Request::OpenSshGroupHealthWatchRoster {
                window_id,
                name,
                addresses,
                profiles,
                dry_run,
            } => {
                self.open_ssh_group_watch_roster(window_id, name, addresses, profiles, dry_run)
                    .await
            }
            Request::GetSshGroupRoster { window_id, tab_id } => {
                self.query_ssh_group_roster(window_id, tab_id, None).await
            }
            Request::WaitSshGroupReady {
                window_id,
                tab_id,
                pane_ids,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "SSH group wait timeout must be 1..=3600 seconds"
                );
                let readiness = match pane_ids {
                    Some(panes) => {
                        validate_group_panes(&panes)?;
                        SshGroupReadiness::Panes(panes)
                    }
                    None => SshGroupReadiness::CheckedShown,
                };
                self.query_ssh_group_roster(
                    window_id,
                    tab_id,
                    Some((Duration::from_secs(timeout_seconds), readiness)),
                )
                .await
            }
            Request::GetSshGroupRun {
                window_id,
                tab_id,
                run_id,
            } => {
                self.query_ssh_group_run(window_id, tab_id, run_id, None)
                    .await
            }
            Request::GetSshGroupRetryPlan {
                window_id,
                tab_id,
                run_id,
            } => self.ssh_group_retry_plan(window_id, tab_id, run_id).await,
            Request::RetrySshGroupRun {
                window_id,
                tab_id,
                run_id,
                pane_ids,
            } => {
                self.retry_ssh_group_run(window_id, tab_id, run_id, pane_ids)
                    .await
            }
            Request::SshGroupQueue {
                window_id,
                tab_id,
                run_id,
                action,
            } => {
                self.change_ssh_group_queue(window_id, tab_id, run_id, action)
                    .await
            }
            Request::InterruptSshGroupCommand {
                window_id,
                tab_id,
                run_id,
                pane_id,
            } => {
                ensure!(pane_id != 0, "pane IDs must be positive");
                self.interrupt_ssh_group_command(window_id, tab_id, run_id, pane_id)
                    .await
            }
            Request::SaveSshGroupReport {
                window_id,
                tab_id,
                run_id,
                path,
                format,
                overwrite,
            } => {
                self.save_ssh_group_report(window_id, tab_id, run_id, path, format, overwrite)
                    .await
            }
            Request::SubmitSshGroupCommand {
                window_id,
                tab_id,
                pane_ids,
                command,
                dry_run,
                canary_pane_id,
                parallel_limit,
                interval_ms,
                queue_expiry_ms,
                stop_on_failure,
                expect_output,
                record_output,
                record_max_bytes,
            } => {
                validate_group_submission(&pane_ids, &command, canary_pane_id)?;
                let options = SshGroupCommandOptions::prepare(
                    dry_run,
                    SshGroupDispatchOverrides {
                        canary_pane_id,
                        parallel_limit,
                        interval_ms,
                        queue_expiry_ms,
                        stop_on_failure,
                    },
                    expect_output,
                    record_output,
                    record_max_bytes,
                )?;
                self.submit_ssh_group_command(window_id, tab_id, pane_ids, command, options)
                    .await
            }
            Request::WaitSshGroupRun {
                window_id,
                tab_id,
                run_id,
                timeout_seconds,
            } => {
                self.query_ssh_group_run(
                    window_id,
                    tab_id,
                    run_id,
                    Some((SshGroupRunWait::Settlement, timeout_seconds)),
                )
                .await
            }
            Request::WaitSshGroupApproval {
                window_id,
                tab_id,
                run_id,
                timeout_seconds,
            } => {
                self.query_ssh_group_run(
                    window_id,
                    tab_id,
                    run_id,
                    Some((SshGroupRunWait::CanaryApproval, timeout_seconds)),
                )
                .await
            }
            Request::WaitSshGroupOutput {
                window_id,
                tab_id,
                run_id,
                pane,
                after_line,
                pattern,
                regex,
                match_case,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "SSH group wait timeout must be 1..=3600 seconds"
                );
                let pattern = ssh_groups::output_pattern(&pattern, regex, match_case)?;
                self.wait_ssh_group_output(
                    window_id,
                    tab_id,
                    run_id,
                    ssh_groups::GroupOutputQuery {
                        pane,
                        after_line,
                        pattern,
                        timeout: Duration::from_secs(timeout_seconds),
                    },
                )
                .await
            }
            Request::GetSshGroupOutput {
                window_id,
                tab_id,
                run_id,
                pane,
                after_line,
                limit,
            } => {
                ensure!(
                    (1..=MAX_SSH_GROUP_OUTPUT_LINES).contains(&limit),
                    "SSH group output limit must be 1..={MAX_SSH_GROUP_OUTPUT_LINES} lines"
                );
                self.query_ssh_group_output(window_id, tab_id, run_id, pane, after_line, limit)
                    .await
            }
            Request::FollowSshGroupOutput { .. } => {
                anyhow::bail!("follow-ssh-group-output requires a streaming reply")
            }
            _ => unreachable!("request routed to execute_sftp_forwards_and_groups"),
        }
    }

    async fn execute_windows_and_workspaces(&self, request: Request) -> Result<Value> {
        match request {
            Request::ListWindows => Ok(self.list_windows()),
            Request::FindWindow {
                name,
                timeout_seconds,
            } => self.find_window(name.as_str(), timeout_seconds).await,
            Request::ListTabs { window_id } => {
                self.tab_order(self.target_id(window_id)?, TabOrder::List)
                    .await
            }
            Request::MarkAlertsRead {
                window_id,
                arrival_ids,
            } => self.mark_alerts_read(self.target_id(window_id)?, &arrival_ids),
            Request::ListAlerts(options) => self.list_alerts(options).await,
            Request::OpenCommandReference {
                query,
                window_id,
                platform,
            } => {
                ensure!(
                    command_reference::insertable(&query),
                    "provide a command or subcommand name"
                );
                let query = command_reference::query(&query);
                ensure!(
                    crate::saved_reference_pages::valid_page_name(&query),
                    "provide a command or subcommand name of at most 128 bytes"
                );
                let platform = platform
                    .as_deref()
                    .map(command_reference::parse_platform)
                    .transpose()?;
                let ui = match window_id {
                    Some(id) => self.window_ui(id)?,
                    None => self.active_ui()?,
                };
                let (reply, response) = oneshot::channel();
                ui(UiRequest::OpenCommandReference {
                    query,
                    platform,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("open-command-reference timed out")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::OpenDiagnostic {
                window_id,
                artifact,
                check,
                stream,
                side,
                line,
                at_time,
                compare_with,
                working_report,
                failing_report,
                before_report,
                after_report,
            } => {
                let launch = DiagnosticLaunch::from_paths(
                    artifact,
                    compare_with,
                    DiagnosticReports {
                        syscall: [working_report, failing_report],
                        capture: [before_report, after_report],
                    },
                )?;
                let launch = launch.with_source_position(
                    check.as_deref(),
                    stream.as_deref(),
                    line,
                    side,
                    at_time.as_deref(),
                )?;
                let ui = self.window_ui(window_id)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::OpenDiagnostic { launch, reply });
                tokio::time::timeout(DIAGNOSTIC_OPEN_TIMEOUT, response)
                    .await
                    .context("open-diagnostic timed out; the viewer may still be loading")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::ReorderTabs { window_id, tab_ids } => {
                self.tab_order(self.target_id(window_id)?, TabOrder::Reorder(tab_ids))
                    .await
            }
            Request::SetTabPosition {
                window_id,
                tab_id,
                position,
            } => {
                self.tab_order(
                    self.target_id(window_id)?,
                    TabOrder::Place(tab_id, position),
                )
                .await
            }
            Request::ListProfiles => {
                let ui = self.active_ui()?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::ListProfiles { reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("list-profiles timed out")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::OpenProfileWindow {
                profile,
                window_name,
                directory,
                cols,
                rows,
            } => {
                let grid = if cols.is_some() || rows.is_some() {
                    let grid = (cols.unwrap_or(120), rows.unwrap_or(32));
                    validate_grid(grid.0, grid.1)?;
                    Some(grid)
                } else {
                    None
                };
                let ui = self.active_ui()?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::OpenProfileWindow {
                    profile,
                    window_name,
                    directory,
                    grid,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("open timed out; the window may have been created")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::ListWorkspaces => {
                let workspaces: Vec<_> = crate::workspace::WorkspaceStore::open()?
                    .load()?
                    .into_iter()
                    .map(|(name, workspace)| {
                        json!({
                            "name": name,
                            "tab_count": workspace.tabs.len(),
                            "pane_count": workspace.pane_count(),
                        })
                    })
                    .collect();
                Ok(json!({ "workspaces": workspaces }))
            }
            Request::GetWorkspace {
                name,
                window_id,
                tab_index,
            } => {
                self.get_workspace(
                    &name,
                    window_id.map(|target| self.target_id(target)).transpose()?,
                    tab_index,
                )
                .await
            }
            Request::RenameWorkspace { name, new_name } => {
                tokio::task::spawn_blocking(move || {
                    let store = crate::workspace::WorkspaceStore::open()?;
                    let expected = store.entry(&name)?;
                    store.rename(&name, &new_name, &expected)?;
                    Ok(json!({ "old_name": name, "name": new_name }))
                })
                .await?
            }
            Request::RepairWorkspace {
                window_id,
                name,
                replacements,
            } => {
                let replacements = workspace_profile_replacements(&replacements)?;
                let ui = self.window_ui(self.target_id(window_id)?)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::RepairWorkspace {
                    name,
                    replacements,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context(
                        "repair-workspace timed out; use get-workspace to check the saved layout",
                    )?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::SaveWorkspace { window_id, name } => {
                let ui = self.window_ui(self.target_id(window_id)?)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::SaveWorkspace { name, reply });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("save-workspace timed out; use list-workspaces to check the catalog")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
            }
            Request::OpenWorkspace {
                window_id,
                name,
                tab_index,
                skip_ssh_commands,
                activate,
            } => {
                let selection = crate::workspace::WorkspaceSelection {
                    tab_index,
                    skip_ssh_commands,
                };
                let ui = self.window_ui(self.target_id(window_id)?)?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::OpenWorkspace {
                    name,
                    selection,
                    activate,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("open-workspace timed out; tabs may have been created")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
                    .map(|result| workspace_preview::opened(result, selection))
            }
            Request::OpenWorkspaceWindow {
                name,
                window_name,
                tab_index,
                skip_ssh_commands,
            } => {
                let selection = crate::workspace::WorkspaceSelection {
                    tab_index,
                    skip_ssh_commands,
                };
                let ui = self.active_ui()?;
                let (reply, response) = oneshot::channel();
                ui(UiRequest::OpenWorkspaceWindow {
                    name,
                    selection,
                    window_name,
                    reply,
                });
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("open-workspace timed out; the window may have been created")?
                    .context("GUI is closed")?
                    .map_err(anyhow::Error::msg)
                    .map(|result| workspace_preview::opened(result, selection))
            }
            Request::List => {
                let mut sessions = Vec::new();
                for (window_id, pane, unread) in self.sessions_with_unread() {
                    let mut session = match Self::describe_pane(&pane).await {
                        Ok(PaneDescription {
                            frame,
                            activity,
                            watches,
                            connection,
                            ssh_interruption,
                            ssh_transport_id,
                        }) => {
                            let mut session = json!({
                                "title": frame.title,
                                "status": frame.status,
                                "cols": frame.size.cols,
                                "rows": frame.size.rows,
                                "prompt": frame.prompt,
                                "connection_generation": frame.connection_generation,
                            });
                            session["activity_id"] = activity.id.into();
                            notifications::add_to(&mut session, watches);
                            if let Some(report) = activity.report {
                                session["activity"] = json!(report);
                            }
                            if let Some(phase) = connection.phase {
                                session["ssh_connection"] = phase.as_json();
                                session["restart_token"] = json!(connection.restart_token);
                            }
                            if let Some(attempt) = connection.attempt {
                                session["ssh_attempt_token"] = json!(attempt);
                            }
                            if let Some(retry) = connection.retry {
                                session["ssh_retry_token"] = json!(retry);
                            }
                            add_ssh_interruption(&mut session, ssh_interruption);
                            if let Some(id) = ssh_transport_id {
                                session["ssh_transport_id"] = id.into();
                            }
                            session
                        }
                        Err(error) => {
                            json!({"status": "unavailable", "error": format!("{error:#}")})
                        }
                    };
                    session["id"] = pane.id.into();
                    session["window_id"] = window_id.into();
                    session["tab_id"] = pane.tab_id.into();
                    if let Some(title) = pane.tab_title {
                        session["tab_title"] = title.into();
                    }
                    if let Some(name) = pane.pane_name {
                        session["pane_name"] = name.into();
                    }
                    session["label"] = pane.label.into();
                    session["active"] = pane.active.into();
                    session["read_only"] = pane.read_only.into();
                    session["visible"] = pane.visible.into();
                    session["unread_alerts"] = unread.into();
                    sessions.push(session);
                }
                Ok(json!({"pid":std::process::id(),"sessions":sessions}))
            }
            _ => unreachable!("request routed to execute_windows_and_workspaces"),
        }
    }

    async fn execute_commands_and_capture(
        &self,
        request: Request,
        capture_png: CapturePng,
    ) -> Result<Value> {
        match request {
            Request::SendText {
                pane,
                data_base64,
                no_paste,
                connection_generation,
            } => {
                ensure!(
                    no_paste,
                    "only raw input is supported; specify --no-paste / no_paste:true"
                );
                ensure!(
                    data_base64.len() <= MAX_BYTES.div_ceil(3) * 4,
                    "input exceeds 1 MiB"
                );
                let bytes = STANDARD
                    .decode(data_base64)
                    .context("invalid data_base64")?;
                ensure!(bytes.len() <= MAX_BYTES, "input exceeds 1 MiB");
                let count = bytes.len();
                let (tx, rx) = oneshot::channel();
                let command = match connection_generation {
                    Some(generation) => Command::ScopedRaw {
                        connection: generation.get(),
                        bytes,
                        reply: tx,
                    },
                    None => Command::Raw(bytes, tx),
                };
                self.pane(pane)?
                    .input
                    .send(command)
                    .context("pane is closed")?;
                tokio::time::timeout(TIMEOUT, rx)
                    .await
                    .context("SSH write timed out; delivery is unknown, do not blindly retry")?
                    .context("SSH connection closed before acknowledging the write")?
                    .map_err(anyhow::Error::msg)?;
                let mut result = json!({"pane":pane,"bytes_written":count});
                if let Some(generation) = connection_generation {
                    result["connection_generation"] = json!(generation);
                }
                Ok(result)
            }
            Request::FindText {
                pattern,
                pane,
                all_panes,
                newest_first,
                context,
                occurrence,
                offset,
                limit,
                regex,
                match_case,
                whole_word,
            } => {
                let options = crate::search::SearchOptions {
                    sensitive: match_case,
                    regex,
                    whole_word,
                };
                ensure!(
                    all_panes != pane.is_some(),
                    "select either one pane or all panes"
                );
                let results =
                    FindResults::from_flags(all_panes, occurrence, offset, limit, context)?;
                self.find_text(pattern, pane, options, results, newest_first, context)
                    .await
            }
            Request::ListCommands { pane, status } => self.list_commands(pane, status).await,
            Request::CommandRuns {
                pane,
                connection_generation,
                id,
            } => {
                self.command_runs(pane.get(), connection_generation, id.get())
                    .await
            }
            Request::FindCommandOutput(query) => self.find_command_output(query).await,
            Request::CompareCommandOutput(query) => self.compare_command_output(query).await,
            Request::GetRunningOutput { pane, start_token } => {
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::ReadRunningOutput(start_token.get(), reply))
                    .context("pane is closed")?;
                let sample = tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("reading running command output timed out")?
                    .context("pane closed before reading running command output")?
                    .map_err(anyhow::Error::msg)?;
                let mut result = serde_json::to_value(sample)?;
                result["pane"] = pane.into();
                Ok(result)
            }
            Request::WaitRunningOutput {
                pane,
                start_token,
                pattern,
                regex,
                match_case,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                let pattern = ssh_groups::output_pattern(&pattern, regex, match_case)?;
                let (reply, response) = oneshot::channel();
                let mut pending = PendingCommandWait {
                    input: self.pane(pane)?.input,
                    response,
                };
                pending
                    .input
                    .send(Command::WaitRunningOutput {
                        start_token: start_token.get(),
                        pattern,
                        reply,
                    })
                    .context("pane is closed")?;
                let matched = tokio::time::timeout(
                    Duration::from_secs(timeout_seconds),
                    &mut pending.response,
                )
                .await
                .context("wait-running-output timed out without a matching line")?
                .context("pane closed before the output matched")?
                .map_err(anyhow::Error::msg)?;
                let mut result = serde_json::to_value(matched)?;
                result["pane"] = pane.into();
                Ok(result)
            }
            Request::GetCommand {
                pane,
                id,
                connection_generation,
                output_file,
            } => {
                self.get_command(pane, id, connection_generation, output_file)
                    .await
            }
            Request::WaitCommand {
                pane,
                after_id,
                connection_generation,
                command,
                output_file,
                timeout_seconds,
            } => {
                self.wait_command(
                    pane,
                    after_id,
                    connection_generation,
                    timeout_seconds,
                    command.as_deref(),
                    output_file,
                )
                .await
            }
            Request::WaitCommandCapture {
                pane,
                start_token,
                output_file,
                timeout_seconds,
            } => {
                self.wait_command_capture(pane, start_token.get(), timeout_seconds, output_file)
                    .await
            }
            Request::InterruptCommand { pane, start_token } => {
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::InterruptCommand {
                        start_token: start_token.get(),
                        reply,
                    })
                    .context("pane is closed")?;
                tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("Ctrl+C write was not confirmed before the timeout")?
                    .context("pane closed before confirming the Ctrl+C write")?
                    .map_err(anyhow::Error::msg)?;
                Ok(json!({"pane":pane,"start_token":start_token,"sent":true}))
            }
            Request::Playback { pane, action } => {
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::Replay { action, reply })
                    .context("pane is closed")?;
                let status = tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("playback control timed out")?
                    .context("pane closed during playback control")?
                    .map_err(anyhow::Error::msg)?;
                let mut result = serde_json::to_value(status)?;
                result["pane"] = pane.into();
                Ok(result)
            }
            Request::Inspect { pane } => {
                let (reply, response) = oneshot::channel();
                self.pane(pane)?
                    .input
                    .send(Command::ReadModes(reply))
                    .context("pane is closed")?;
                let inspection = tokio::time::timeout(TIMEOUT, response)
                    .await
                    .context("pane inspection timed out")?
                    .context("pane closed before inspection")?;
                let mut report = inspection.modes.as_json();
                notifications::add_to(&mut report, inspection.watches);
                report["pane"] = pane.into();
                report["connection_generation"] = inspection.connection_generation.into();
                if let Some(directory) = inspection.reported_directory {
                    report["reported_directory"] = directory.as_ref().into();
                }
                if let Some(command) = inspection.running_command {
                    let elapsed = command.elapsed_ms();
                    report["running_command"] = json!({
                        "id": command.id,
                        "start_token": command.start_token,
                        "command": command.command.as_deref(),
                        "reported_directory": command.reported_directory.as_deref(),
                        "started_unix_ms": command.started_unix_ms,
                        "elapsed_ms": elapsed,
                        "baseline": command_history::baseline_json(inspection.running_baseline, Some(elapsed)),
                    });
                }
                if let Some(ssh) = inspection.ssh {
                    report["ssh"] = serde_json::to_value(ssh.as_ref())?;
                }
                if let Some(transport) = inspection.ssh_transport {
                    report["ssh_transport"] = serde_json::to_value(transport.as_ref())?;
                }
                if let Some(connection) = inspection.ssh_connection {
                    report["ssh_connection"] = connection.as_json();
                }
                if let Some(setup) = inspection.ssh_setup {
                    report["ssh_setup"] = serde_json::to_value(setup)?;
                }
                add_ssh_interruption(&mut report, inspection.ssh_interruption);
                if let Some(progress) = inspection.ssh_progress {
                    report["ssh_progress"] = serde_json::to_value(progress.as_ref())?;
                }
                Ok(report)
            }
            Request::GetText { pane } => {
                let (frame, size) = Self::capture(&self.pane(pane)?).await?;
                let lines: Vec<_> = frame
                    .rows
                    .iter()
                    .map(|line| line.as_str().trim_end_matches(' ').to_owned())
                    .collect();
                Ok(json!({
                    "pane": pane,
                    "generation": frame.generation,
                    "connection_generation": frame.connection_generation,
                    "cols": size.cols,
                    "rows": size.rows,
                    "lines": lines,
                    "text": lines.join("\n"),
                    "title": frame.title,
                    "status": frame.status,
                    "alternate_screen": frame.alternate,
                }))
            }
            Request::ComparePaneText(comparison) => self.compare_pane_text(comparison).await,
            Request::SaveText {
                pane,
                path,
                view,
                connection_generation,
                overwrite,
            } => {
                self.save_text(pane, path, view, connection_generation, overwrite)
                    .await
            }
            Request::Screenshot { pane, path } => {
                ensure!(path.is_absolute(), "screenshot path must be absolute");
                let (target, capture_png) = self.capture_for(pane, capture_png)?;
                let (frame, size) = Self::capture(&target).await?;
                let generation = frame.generation;
                let mut result = save_screenshot(capture_png, frame, size, path).await?;
                result["pane"] = pane.into();
                result["generation"] = generation.into();
                Ok(result)
            }
            _ => unreachable!("request routed to execute_commands_and_capture"),
        }
    }
}
async fn save_screenshot(
    capture_png: CapturePng,
    frame: impl std::borrow::Borrow<Snapshot> + Send + 'static,
    size: TerminalSize,
    path: PathBuf,
) -> Result<Value> {
    tokio::task::spawn_blocking(move || {
        let (width, height) = capture_png(frame.borrow(), size, &path)?;
        Ok(json!({"path": path, "width": width, "height": height}))
    })
    .await?
}

pub fn validate_split_percent(percent: f64) -> Result<()> {
    ensure!(
        percent > 0.0 && percent < 100.0,
        "split percentage must be greater than 0 and less than 100"
    );
    Ok(())
}

fn validate_grid(cols: usize, rows: usize) -> Result<()> {
    ensure!(
        (1..=1000).contains(&cols) && (1..=500).contains(&rows),
        "grid must be 1..=1000 columns and 1..=500 rows"
    );
    Ok(())
}

pub fn pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\w11term-{pid}")
}
pub fn desktop_scope() -> Result<(String, u32, u32)> {
    security::current_scope()
}

pub fn discovery_dir() -> Result<PathBuf> {
    if security::is_elevated()? {
        return Ok(security::elevated_data_dir()?.join("instances"));
    }
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?)
            .join("w11term")
            .join("instances"),
    )
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Instance {
    pub version: u32,
    pub pid: u32,
    pub pipe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_windows: Option<Vec<WorkspaceHint>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceHint {
    pub window_id: WindowId,
    pub workspace: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkspaceMatch {
    window_id: WindowId,
    hwnd: usize,
}

/// Owns the listener and discovery record. Drop stops it and removes our record.
pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
    manifest: PathBuf,
    registry: Registry,
}
impl Server {
    pub fn start(
        registry: Registry,
        capture_png: impl Fn(&Snapshot, TerminalSize, &Path) -> Result<(u32, u32)>
        + Send
        + Sync
        + 'static,
    ) -> Result<Self> {
        Self::start_in_directory(registry, capture_png, discovery_dir()?)
    }
    /// Embedders/tests can isolate discovery records without changing process environment.
    pub fn start_in_directory(
        registry: Registry,
        capture_png: impl Fn(&Snapshot, TerminalSize, &Path) -> Result<(u32, u32)>
        + Send
        + Sync
        + 'static,
        directory: PathBuf,
    ) -> Result<Self> {
        let capture_png: CapturePng = Arc::new(capture_png);
        std::fs::create_dir_all(&directory)?;
        let pid = std::process::id();
        let manifest = directory.join(format!("{pid}.json"));
        let worker_manifest = manifest.clone();
        let process_registry = registry.clone();
        let (stop_tx, stop_rx) = oneshot::channel();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new().name("terminal-control".into()).spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            runtime.block_on(async move {
                let security = match PipeSecurity::new() { Ok(s)=>Arc::new(s), Err(e)=>{let _=ready_tx.send(Err(e)); return;} };
                let name = pipe_name(pid);
                let mut listener = match security.create(&name, true) {Ok(p)=>p,Err(e)=>{let _=ready_tx.send(Err(e));return;}};
                let _ = ready_tx.send(Ok(()));
                let ingress = Arc::new(tokio::sync::Semaphore::new(32));
                let commands = Arc::new(tokio::sync::Semaphore::new(8));
                let waits = Arc::new(tokio::sync::Semaphore::new(16));
                tokio::pin!(stop_rx);
                loop {
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        connected = listener.connect() => {
                            if let Err(e) = connected { log::error!("control pipe: {e}"); break; }
                            let next = match security.create(&name, false) {Ok(p)=>p,Err(e)=>{log::error!("control pipe: {e:#}");break;}};
                            let client = std::mem::replace(&mut listener, next);
                            if let Ok(permit) = ingress.clone().try_acquire_owned() {
                                let registry = registry.clone();
                                let capture_png=capture_png.clone(); let security=security.clone();
                                let commands=commands.clone(); let waits=waits.clone();
                                tokio::spawn(async move { let _permit=permit; if let Err(error)=serve(client, registry, capture_png, security, commands, waits).await { log::warn!("control request failed: {error:#}"); } });
                            } else {
                                // Bound overload handling too: never spawn an unbounded rejection task.
                                let mut client=client;
                                let _=tokio::time::timeout(Duration::from_millis(250), write_reply(&mut client,
                                    Err(anyhow::anyhow!("busy: control connection limit reached")))).await;
                            }
                        }
                    }
                }
            });
            let _=std::fs::remove_file(worker_manifest);
        })?;
        ready_rx.recv().context("control server startup failed")??;
        let server = Self {
            stop: Some(stop_tx),
            worker: Some(worker),
            manifest,
            registry: process_registry,
        };
        server.registry.set_manifest(server.manifest.clone())?;
        Ok(server)
    }

    pub fn publish_workspace(&self, workspace: Option<String>) -> Result<()> {
        self.publish_window_workspace(self.registry.window_id(), workspace)
    }

    pub fn publish_window_workspace(&self, id: WindowId, workspace: Option<String>) -> Result<()> {
        self.registry.publish_workspace(id, workspace)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.registry.stop_publishing();
        let _ = std::fs::remove_file(&self.manifest);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct CancelTransferOnDrop(crate::sftp::TransferCancel);

impl Drop for CancelTransferOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

// Keep stop/interrupt, listing and pane control available while SSH is busy.
// This pool also monitors the peer and drops pending work on disconnect.
fn uses_wait_capacity(request: &Request) -> bool {
    matches!(
        request,
        Request::Sftp { .. }
            | Request::LinuxTriage { .. }
            | Request::PreviewCpuProfile { .. }
            | Request::CaptureCpuProfile { .. }
            | Request::PreviewCpuCommand { .. }
            | Request::CaptureCpuCommand { .. }
            | Request::PreviewPacketCapture { .. }
            | Request::CheckDiagnosticTools { .. }
            | Request::ListPacketInterfaces { .. }
            | Request::PreviewSyscallCapture { .. }
            | Request::CaptureSyscalls { .. }
            | Request::CapturePackets { .. }
            | Request::SshHealthSnapshot { .. }
            | Request::RustmushTuiSnapshot { .. }
            | Request::WaitForRustmushTui(_)
            | Request::SshDockerUsageSnapshot { .. }
            | Request::SshDockerUsageRecord { .. }
            | Request::SshCheckDockerUsageRepeat(_)
            | Request::LinuxTriageMany { .. }
            | Request::SshGroupHealthSnapshot { .. }
            | Request::SshHealthHistory { .. }
            | Request::SshHealthLog { .. }
            | Request::WaitForSshLog(_)
            | Request::WaitForDockerEvent(_)
            | Request::WaitForSshHealth(_)
            | Request::SshHealthOomLog { .. }
            | Request::SshHealthServiceRuns { .. }
            | Request::SshHealthTimers { .. }
            | Request::SshHealthTimer { .. }
            | Request::CompareSshWatchJournals(_)
            | Request::CompareSshDockerPeakEvidence(_)
            | Request::CompareSshServiceRuns { .. }
            | Request::SshGroupFileSnapshot { .. }
            | Request::CompareSftpFolders { .. }
            | Request::SaveSftpFolderReference { .. }
            | Request::CheckSftpDeployment { .. }
            | Request::CheckSftpDeployments { .. }
            | Request::CheckSshGroupDeployments { .. }
            | Request::SshHealthRecord { .. }
            | Request::SshDescriptorRecord { .. }
            | Request::SshProcessStorageRecord { .. }
            | Request::SshProcessThreads { .. }
            | Request::SshProcessMemorySnapshot { .. }
            | Request::SshProcessMemoryRecord { .. }
            | Request::WaitForText { .. }
            | Request::ComparePaneText(PaneTextComparison {
                wait_seconds: Some(_),
                ..
            })
            | Request::ListAlerts(AlertList {
                timeout_seconds: Some(_),
                ..
            })
            | Request::FindWindow {
                timeout_seconds: Some(_),
                ..
            }
            | Request::WaitForActivity { .. }
            | Request::WaitCommand { .. }
            | Request::WaitCommandCapture { .. }
            | Request::WaitRunningOutput { .. }
            | Request::WaitSshConnected { .. }
            | Request::WaitSshDisconnected { .. }
            | Request::WaitLocalForward { .. }
            | Request::WaitPaneExit { .. }
            | Request::WaitSftpTransfer { .. }
            | Request::WaitSshGroupRun { .. }
            | Request::WaitSshGroupApproval { .. }
            | Request::WaitSshGroupOutput { .. }
            | Request::FollowSshGroupOutput { .. }
            | Request::WaitSshGroupReady { .. }
            | Request::Events {
                timeout_seconds: 1..,
                ..
            }
    )
}

async fn serve(
    mut pipe: NamedPipeServer,
    registry: Registry,
    capture_png: CapturePng,
    security: Arc<PipeSecurity>,
    commands: Arc<tokio::sync::Semaphore>,
    waits: Arc<tokio::sync::Semaphore>,
) -> Result<()> {
    let mut read = BufReader::new(&mut pipe).take((MAX_LINE + 1) as u64);
    let mut line = Vec::new();
    tokio::time::timeout(TIMEOUT, read.read_until(b'\n', &mut line)).await??;
    drop(read);
    let result = if let Err(error) = security.authorize(&pipe) {
        Err(error)
    } else if line.len() > MAX_LINE {
        Err(anyhow::anyhow!("request exceeds 2 MiB"))
    } else if !line.ends_with(b"\n") {
        Err(anyhow::anyhow!("request must end with newline"))
    } else {
        match serde_json::from_slice::<Request>(&line) {
            Ok(r) => {
                let is_wait = uses_wait_capacity(&r);
                let pool = if is_wait { waits } else { commands };
                match pool.try_acquire_owned() {
                    Ok(_permit) => match r {
                        Request::FollowSshGroupOutput {
                            window_id,
                            tab_id,
                            run_id,
                            pane,
                            after_line,
                            timeout_seconds,
                        } => {
                            let (mut reader, mut writer) = tokio::io::split(&mut pipe);
                            let follow = registry.follow_ssh_group_output(
                                &mut writer,
                                ssh_groups::GroupOutputFollow {
                                    window: window_id,
                                    tab: tab_id,
                                    run: run_id,
                                    pane,
                                    after_line,
                                    timeout_seconds,
                                },
                            );
                            return while_client_waits(&mut reader, follow)
                                .await
                                .unwrap_or(Ok(()));
                        }
                        request if is_wait => {
                            let execution = registry.execute(request, capture_png);
                            let Some(result) = while_client_waits(&mut pipe, execution).await
                            else {
                                return Ok(());
                            };
                            result
                        }
                        request => registry.execute(request, capture_png).await,
                    },
                    Err(_) => Err(anyhow::anyhow!(
                        "busy: control request capacity reached; request was not executed"
                    )),
                }
            }
            Err(e) => Err(e.into()),
        }
    };
    write_reply(&mut pipe, result).await
}
async fn while_client_waits<T>(
    reader: &mut (impl AsyncRead + Unpin),
    wait: impl Future<Output = T>,
) -> Option<T> {
    // A valid client sends one request and then reads replies. Any further
    // input, including a broken pipe or EOF, ends its pending wait.
    let mut probe = [0];
    tokio::select! {
        biased;
        _ = reader.read(&mut probe) => None,
        result = wait => Some(result),
    }
}

struct PendingCommandWait<T> {
    input: mpsc::UnboundedSender<Command>,
    response: oneshot::Receiver<Result<T, &'static str>>,
}

impl<T> Drop for PendingCommandWait<T> {
    fn drop(&mut self) {
        self.response.close();
        let _ = self.input.send(Command::PruneCommandWaits);
    }
}

async fn write_reply(pipe: &mut (impl AsyncWrite + Unpin), result: Result<Value>) -> Result<()> {
    let mut bytes = serde_json::to_vec(&Reply::from_result(result))?;
    bytes.push(b'\n');
    tokio::time::timeout(TIMEOUT, pipe.write_all(&bytes)).await??;
    Ok(())
}

async fn connect(pid: u32) -> Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    let start = std::time::Instant::now();
    loop {
        match ClientOptions::new()
            .security_qos_flags(windows::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION.0)
            .open(pipe_name(pid))
        {
            Ok(pipe) => {
                security::verify_server(&pipe, pid)?;
                return Ok(pipe);
            }
            Err(e) if e.raw_os_error() == Some(231) && start.elapsed() < Duration::from_secs(2) => {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("no accessible w11term instance at PID {pid}; nothing was started")
                });
            }
        }
    }
}
pub async fn discover() -> Result<Vec<Instance>> {
    let mut instances = Vec::new();
    for instance in discovery_records(&discovery_dir()?)? {
        if connect(instance.pid).await.is_ok() {
            instances.push(instance);
        }
    }
    Ok(instances)
}

/// Discovery files are hints. Confirm the workspace with the authenticated server
/// before using a PID, including when Windows recycles a stale record's PID.
pub struct WorkspaceOwner {
    pub pid: u32,
    pub window_id: Option<WindowId>,
    pub hwnd: usize,
    process: Arc<OwnedHandle>,
}

impl WorkspaceOwner {
    pub fn is_running(&self) -> Result<bool> {
        match unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(std::io::Error::last_os_error()).context("Checking workspace process"),
        }
    }
}

pub async fn workspace_owner(key: &str) -> Result<Option<WorkspaceOwner>> {
    workspace_owner_for(key, None).await
}

pub async fn workspace_owner_for(
    key: &str,
    caller: Option<WindowId>,
) -> Result<Option<WorkspaceOwner>> {
    workspace_owner_in(&discovery_dir()?, key, caller).await
}

async fn workspace_owner_in(
    directory: &Path,
    key: &str,
    caller: Option<WindowId>,
) -> Result<Option<WorkspaceOwner>> {
    let mut records = discovery_records(directory)?;
    let current = std::process::id();
    records.sort_by_key(|record| record.pid != current);
    let mut owners = Vec::new();
    for instance in records {
        let modern = instance.workspace_windows.is_some();
        if !instance.workspace_windows.as_ref().map_or_else(
            || instance.workspace.as_deref() == Some(key),
            |windows| windows.iter().any(|w| w.workspace == key),
        ) {
            continue;
        }
        let pipe = match connect(instance.pid).await {
            Ok(pipe) => pipe,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        // Keep this process object alive through activation. Windows cannot recycle
        // the PID between the reply on this very pipe and the HWND lookup.
        let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, instance.pid) } {
            Ok(handle) => handle,
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => continue,
            Err(error) => return Err(error).context("Opening workspace process"),
        };
        let process = Arc::new(unsafe { OwnedHandle::from_raw_handle(handle.0) });
        let owner = WorkspaceOwner {
            pid: instance.pid,
            window_id: None,
            hwnd: 0,
            process: process.clone(),
        };
        let request = if modern {
            Request::WorkspaceWindows {
                key: key.to_owned(),
            }
        } else {
            Request::WorkspaceIdentity
        };
        let reply = match call_on(pipe, &request).await {
            Ok(reply) => reply,
            Err(_) if !owner.is_running()? => continue,
            Err(error) => return Err(error),
        };
        ensure!(
            reply.ok,
            "Could not verify workspace owner: {}",
            reply.error.unwrap_or_default()
        );
        if !owner.is_running()? {
            continue;
        }
        if modern {
            let matches: Vec<WorkspaceMatch> = serde_json::from_value(
                reply
                    .result
                    .context("Missing workspace window identities")?,
            )?;
            for matched in matches {
                ensure!(matched.window_id != 0, "Invalid workspace window ID");
                let window = WorkspaceOwner {
                    pid: owner.pid,
                    process: process.clone(),
                    window_id: Some(matched.window_id),
                    hwnd: matched.hwnd,
                };
                if window.pid == current && window.window_id == caller {
                    return Ok(Some(window));
                }
                owners.push(window);
            }
        } else if reply.result.as_ref().and_then(Value::as_str) == Some(key) {
            owners.push(owner);
        }
    }
    ensure!(
        owners.len() < 2,
        "Multiple windows have this workspace open (PIDs {}). Switch from the window you want to use.",
        owners
            .iter()
            .map(|owner| match owner.window_id {
                Some(id) => format!("{} window {id}", owner.pid),
                None => owner.pid.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(owners.pop())
}

fn discovery_records(directory: &Path) -> Result<Vec<Instance>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut instances = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.path().extension().is_none_or(|s| s != "json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(instance) = serde_json::from_slice::<Instance>(&bytes) else {
            continue;
        };
        if entry.file_name() == std::ffi::OsString::from(format!("{}.json", instance.pid))
            && instance.version == VERSION
            && instance.pipe == pipe_name(instance.pid)
        {
            instances.push(instance);
        }
    }
    instances.sort_by_key(|i| i.pid);
    Ok(instances)
}
pub async fn resolve_pid(pid: Option<u32>) -> Result<u32> {
    Ok(match pid {
        Some(p) => p,
        None => {
            let instances = discover().await?;
            ensure!(
                !instances.is_empty(),
                "no running w11term instance; nothing was started"
            );
            ensure!(
                instances.len() == 1,
                "multiple w11term instances; specify --pid (running PIDs: {})",
                instances
                    .iter()
                    .map(|i| i.pid.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            instances[0].pid
        }
    })
}

pub async fn call(pid: Option<u32>, request: &Request) -> Result<Reply> {
    call_on(connect(resolve_pid(pid).await?).await?, request).await
}

async fn write_request(pipe: &mut NamedPipeClient, request: &Request) -> Result<()> {
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    ensure!(bytes.len() <= MAX_LINE, "request exceeds 2 MiB");
    tokio::time::timeout(TIMEOUT, pipe.write_all(&bytes)).await??;
    Ok(())
}

pub async fn follow(
    pid: Option<u32>,
    request: &Request,
    mut on_reply: impl FnMut(&Reply) -> Result<()>,
) -> Result<bool> {
    let Request::FollowSshGroupOutput {
        timeout_seconds, ..
    } = request
    else {
        anyhow::bail!("request does not use streaming replies");
    };
    let mut pipe = connect(resolve_pid(pid).await?).await?;
    write_request(&mut pipe, request).await?;
    let mut read = BufReader::new(pipe);
    let mut response = Vec::new();
    let deadline =
        tokio::time::Instant::now() + Duration::from_secs((*timeout_seconds).clamp(1, 3600) + 15);
    loop {
        response.clear();
        tokio::time::timeout_at(
            deadline,
            (&mut read)
                .take((MAX_LINE + 1) as u64)
                .read_until(b'\n', &mut response),
        )
        .await
        .context("control output stream timed out")??;
        ensure!(
            !response.is_empty(),
            "control output stream ended without a final reply"
        );
        ensure!(
            response.len() <= MAX_LINE,
            "control output reply exceeds 2 MiB"
        );
        let reply = decode_reply(&response)?;
        on_reply(&reply)?;
        if !reply.ok {
            return Ok(false);
        }
        match reply
            .result
            .as_ref()
            .and_then(|result| result.get("kind"))
            .and_then(Value::as_str)
        {
            Some("settled") => return Ok(true),
            Some("gap" | "line") => {}
            _ => anyhow::bail!("unrecognized control output record"),
        }
    }
}

async fn call_on(mut pipe: NamedPipeClient, request: &Request) -> Result<Reply> {
    write_request(&mut pipe, request).await?;
    // A full deployment check can report paths from both bounded folder inventories.
    let reply_limit = if matches!(request, Request::CheckSftpDeployment { .. }) {
        64 * 1024 * 1024
    } else {
        32 * 1024 * 1024
    };
    let mut read = BufReader::new(pipe).take(reply_limit);
    let mut response = Vec::new();
    let health_queue = crate::ssh::health::QUEUE_TIMEOUT.as_secs();
    tokio::time::timeout(
        Duration::from_secs(match request {
            Request::OpenDiagnostic { .. } => DIAGNOSTIC_OPEN_TIMEOUT.as_secs() + 5,
            Request::SshHealthSnapshot { .. }
            | Request::RustmushTuiSnapshot { .. }
            | Request::SshDockerUsageSnapshot { .. }
            | Request::SshHealthTimer {
                calendar_rule: Some(_),
                ..
            } => TIMEOUT.as_secs() + 20 + 2 * health_queue,
            Request::SshProcessMemorySnapshot { .. }
            | Request::SshHealthServiceRuns { .. }
            | Request::SshHealthTimers { .. }
            | Request::SshHealthTimer { .. } => TIMEOUT.as_secs() + 20 + health_queue,
            Request::SshHealthHistory { .. } => TIMEOUT.as_secs() + 20,
            Request::SshGroupHealthSnapshot {
                timeout_seconds,
                wait_connected_seconds,
                ..
            } => {
                (*timeout_seconds).clamp(1, crate::ssh::health::group::SNAPSHOT_TIMEOUT_MAX_SECONDS)
                    + wait_connected_seconds
                        .unwrap_or(0)
                        .min(crate::ssh::health::group::watch::MAX_CONNECTION_WAIT_SECONDS)
                    + TIMEOUT.as_secs()
                    + 10
            }
            Request::SshHealthLog { .. } | Request::SshHealthOomLog { .. } => {
                TIMEOUT.as_secs() + 55 + health_queue
            }
            Request::CompareSshDockerPeakEvidence(_)
            | Request::CompareSshWatchJournals(_)
            | Request::CompareSshServiceRuns {
                before_range: Some(_),
                ..
            }
            | Request::CompareSshServiceRuns {
                after_range: Some(_),
                ..
            } => 180,
            Request::CompareSshServiceRuns {
                first_seconds: Some(_),
                ..
            } => 180 + 2 * health_queue,
            Request::CompareSshServiceRuns { .. } => TIMEOUT.as_secs() + 35 + 2 * health_queue,
            Request::SshHealthRecord {
                seconds,
                oom_evidence_file: Some(_),
                ..
            } => {
                (*seconds).min(crate::ssh::health::RECORD_MAX_SECONDS)
                    + TIMEOUT.as_secs()
                    + 85
                    + health_queue
            }
            Request::SshHealthRecord { seconds, .. }
            | Request::SshDockerUsageRecord { seconds, .. }
            | Request::SshDescriptorRecord { seconds, .. }
            | Request::SshProcessMemoryRecord { seconds, .. }
            | Request::SshProcessStorageRecord { seconds, .. } => {
                (*seconds).min(crate::ssh::health::RECORD_MAX_SECONDS) + TIMEOUT.as_secs() + 30
            }
            Request::SshCheckDockerUsageRepeat(_) => {
                crate::ssh::health::RECORD_MAX_SECONDS + TIMEOUT.as_secs() + 30
            }
            Request::LinuxTriage { .. } => crate::ssh::triage::DEADLINE.as_secs() + 20,
            Request::LinuxTriageMany { .. } => crate::ssh::triage::DEADLINE.as_secs() + 30,
            Request::CapturePackets { .. } => crate::ssh::triage::packet_capture::CONTROL_SECONDS,
            Request::CaptureSyscalls { .. } => crate::ssh::triage::syscall_capture::CONTROL_SECONDS,
            Request::CaptureCpuProfile {
                perf_data_file: Some(_),
                ..
            }
            | Request::CaptureCpuCommand {
                perf_data_file: Some(_),
                ..
            } => {
                crate::ssh::triage::cpu_profile::CONTROL_TIMEOUT_SECONDS
                    + crate::ssh::PERF_DATA_TRANSFER_SECONDS
            }
            Request::PreviewCpuProfile { .. }
            | Request::CaptureCpuProfile { .. }
            | Request::PreviewCpuCommand { .. }
            | Request::CaptureCpuCommand { .. } => {
                crate::ssh::triage::cpu_profile::CONTROL_TIMEOUT_SECONDS
            }
            Request::Sftp {
                timeout_seconds, ..
            }
            | Request::CompareSftpFolders {
                timeout_seconds, ..
            }
            | Request::SaveSftpFolderReference {
                timeout_seconds, ..
            } => (*timeout_seconds).clamp(1, 3600) + 5,
            Request::CheckSftpDeployment {
                timeout_seconds, ..
            }
            | Request::SshGroupFileSnapshot {
                timeout_seconds, ..
            } => (*timeout_seconds).clamp(1, 3600) + 15,
            Request::CheckSftpDeployments {
                timeout_seconds, ..
            } => (*timeout_seconds).clamp(1, 3600) + 30,
            Request::CheckSshGroupDeployments {
                timeout_seconds, ..
            } => (*timeout_seconds).clamp(1, 3600) + 40,
            Request::ComparePaneText(PaneTextComparison {
                wait_seconds: Some(timeout_seconds),
                ..
            })
            | Request::ListAlerts(AlertList {
                timeout_seconds: Some(timeout_seconds),
                ..
            })
            | Request::FindWindow {
                timeout_seconds: Some(timeout_seconds),
                ..
            }
            | Request::WaitForText {
                timeout_seconds, ..
            }
            | Request::WaitForActivity {
                timeout_seconds, ..
            }
            | Request::WaitForSshLog(WaitForSshLog {
                timeout_seconds, ..
            })
            | Request::WaitForDockerEvent(WaitForDockerEvent {
                timeout_seconds, ..
            })
            | Request::WaitForSshHealth(WaitForSshHealth {
                timeout_seconds, ..
            })
            | Request::WaitForRustmushTui(WaitForRustmushTui {
                timeout_seconds, ..
            })
            | Request::WaitCommand {
                timeout_seconds, ..
            }
            | Request::WaitCommandCapture {
                timeout_seconds, ..
            }
            | Request::WaitRunningOutput {
                timeout_seconds, ..
            }
            | Request::WaitSshConnected {
                timeout_seconds, ..
            }
            | Request::WaitSshDisconnected {
                timeout_seconds, ..
            }
            | Request::WaitLocalForward {
                timeout_seconds, ..
            }
            | Request::WaitPaneExit {
                timeout_seconds, ..
            }
            | Request::WaitSftpTransfer {
                timeout_seconds, ..
            }
            | Request::WaitSshGroupRun {
                timeout_seconds, ..
            }
            | Request::WaitSshGroupApproval {
                timeout_seconds, ..
            }
            | Request::WaitSshGroupOutput {
                timeout_seconds, ..
            }
            | Request::WaitSshGroupReady {
                timeout_seconds, ..
            }
            | Request::Events {
                timeout_seconds, ..
            } => (*timeout_seconds).min(3600) + 15,
            _ => 30,
        }),
        read.read_until(b'\n', &mut response),
    )
    .await
    .context("control reply timed out; command may have completed")??;
    decode_reply(&response)
}

fn decode_reply(response: &[u8]) -> Result<Reply> {
    ensure!(response.ends_with(b"\n"), "incomplete control reply");
    let reply: Reply = serde_json::from_slice(response)?;
    ensure!(
        reply.version == VERSION,
        "unsupported control protocol version"
    );
    Ok(reply)
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    #[tokio::test]
    async fn verifies_workspace_identity_against_live_server_and_ignores_dead_pid() {
        let directory = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        let server = Server::start_in_directory(
            Registry::for_workspace(Some("desk".into())),
            |_, _, _| unreachable!(),
            directory.path().into(),
        )
        .unwrap();
        assert_eq!(
            workspace_owner_in(directory.path(), "desk", None)
                .await
                .unwrap()
                .map(|owner| owner.pid),
            Some(pid)
        );
        let record = directory.path().join(format!("{pid}.json"));
        let old_hint = std::fs::read(&record).unwrap();
        let mut legacy: Value = serde_json::from_slice(&old_hint).unwrap();
        legacy.as_object_mut().unwrap().remove("workspace_windows");
        std::fs::write(&record, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let older = workspace_owner_in(directory.path(), "desk", None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((older.pid, older.window_id), (pid, None));

        let sibling = server
            .registry
            .register_window(2, Some("desk".into()))
            .unwrap();
        assert!(
            workspace_owner_in(directory.path(), "desk", None)
                .await
                .is_err()
        );
        for id in [1, 2] {
            let exact = workspace_owner_in(directory.path(), "desk", Some(id))
                .await
                .unwrap()
                .unwrap();
            assert_eq!((exact.pid, exact.window_id), (pid, Some(id)));
        }
        sibling.unregister().unwrap();
        server.publish_workspace(Some("other".into())).unwrap();
        assert_eq!(
            workspace_owner_in(directory.path(), "other", None)
                .await
                .unwrap()
                .map(|owner| owner.pid),
            Some(pid)
        );
        std::fs::write(&record, &old_hint).unwrap();
        assert_eq!(
            workspace_owner_in(directory.path(), "desk", None)
                .await
                .unwrap()
                .map(|owner| owner.pid),
            None
        );
        drop(server);
        std::fs::write(&record, old_hint).unwrap();
        assert_eq!(
            workspace_owner_in(directory.path(), "desk", None)
                .await
                .unwrap()
                .map(|owner| owner.pid),
            None
        );
    }
}
