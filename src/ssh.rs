//! Embedded SSH transport, interactive authentication, and reconnect lifecycle.
pub mod agent;
mod authentication;
mod durability;
mod endpoint;
#[cfg(test)]
mod folder_mount_fixture;
mod folder_share;
mod game_resume;
pub mod health;
mod herdr;
mod known_hosts;
mod local_forward;
mod negotiation;
mod sharing;
mod shell;
mod transport;
pub(crate) mod triage;
pub use authentication::{AdditionalSshAuthentication, SshKeySource, VerifiedSshAuthentication};
pub(crate) use durability::DurableControl;
pub(crate) use durability::Start as DurableStart;
pub use durability::{DurableAction, DurablePhase, DurableState};
pub use endpoint::Endpoint;
pub use folder_share::{
    FolderMount, FolderMountStatus, FolderRoot, MountedFolder, valid_mount_name,
};
pub use local_forward::{LocalForward, LocalForwardStatus};
pub use negotiation::InitialSshAlgorithms;
pub(crate) use sharing::{
    ConnectionOffer, LoginGate, NETWORK, SessionOpener, ShareSlot, Sharing, TransportWatch,
};
pub use sharing::{ConnectionShare, SshTransport, VerifiedSshPeer, VerifiedSshRoute};
pub(crate) use shell::quote;
pub(crate) use transport::{AttemptStopped, Handler, run_with_sharing};
pub use transport::{
    Event, run, run_configured, test_connection, test_connection_home, test_connection_route,
    test_connection_with_progress,
};
pub use triage::capture_job::CaptureStop;
pub use triage::capture_job::CaptureStop as SyscallCaptureStop;
pub use triage::cpu_profile::launch::{CpuLaunchOptions, CpuLaunchPlan, CpuWorkloadOutcome};
pub use triage::cpu_profile::{
    CpuCaptureSettings, CpuProfileCaptureReport, CpuProfilePlan, CpuProfileReportArtifact,
    CpuProfileReportReview, CpuProfileReportTarget, CpuProfileSampling, CpuProfileSamplingField,
    CpuProfileSummary, PERF_DATA_TRANSFER_SECONDS, PerfDataArtifact, verify_cpu_profile_report,
};
pub use triage::intervals as triage_intervals;
pub use triage::packet_capture::{
    BudgetTarget as PacketBudgetTarget, Capture as PacketCapture,
    CaptureComparison as PacketCaptureComparison, CaptureExcerpt as PacketCaptureExcerpt,
    CaptureExcerptPair as PacketCaptureExcerptPair,
    CaptureExcerptPairPlan as PacketCaptureExcerptPairPlan,
    CaptureExcerptPlan as PacketCaptureExcerptPlan, CaptureInterface as PacketCaptureInterface,
    CaptureInterfaces as PacketCaptureInterfaces, CaptureReportDetails, CaptureReportReview,
    CaptureReportVerification, ConversationChange as PacketConversationChange,
    ConversationEndpoints as PacketConversationEndpoints,
    ConversationQuery as PacketConversationQuery, LocalCapture as LocalPacketCapture,
    Plan as PacketCapturePlan, Scope as PacketCaptureScope,
    ServiceEndpoint as PacketServiceEndpoint, ip_protocol_label,
    open_capture_comparison_in_wireshark, open_capture_conversation_in_wireshark,
    open_capture_conversation_interval_in_wireshark, open_capture_in_wireshark,
    open_capture_interval_in_wireshark, open_capture_pair_in_wireshark,
    open_capture_transport_in_wireshark, verify_packet_capture_report,
};
pub use triage::pidstat::{PidstatRow as TriagePidstatRow, parse as parse_triage_pidstat};
pub use triage::reviewed::{ReviewedCheck, ReviewedProgress};
pub use triage::syscall_capture::{
    Capture as SyscallCapture, Plan as SyscallCapturePlan, SyscallCaptureReport,
    SyscallCaptureReportReview, verify_syscall_capture_report,
};
pub use triage::tool_help::{DiagnosticTools, ToolUnavailable, ToolUnavailable as PerfUnavailable};
pub use triage::{
    Delta as TriageDelta, Finding as TriageFinding, Metric as TriageMetric, Plan as TriagePlan,
    Report as TriageReport, Resource as TriageResource, Sample as TriageSample,
    SampleStatus as TriageSampleStatus, StreamLimit as TriageStreamLimit, Target as TriageTarget,
    TriageBatch, TriageBatchComparison, TriageBatchComparisonRow, TriageBatchOutcome,
    TriageBatchStatus, TriageBatchTarget, TriageFleetBudgetIssue, TriageFleetBudgetLimit,
    TriageFleetBudgetReport, TriageFleetBudgetRow,
};

/// Quote one printable argument, including an empty one, for a POSIX shell.
pub fn posix_shell_argument(value: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        !value
            .chars()
            .any(crate::diagnostic_text::approval_requires_escape),
        "Cannot copy an argument containing invisible or control characters."
    );
    Ok(quote(value))
}

/// Format one absolute remote path for pasting as an argument in a POSIX shell.
/// Refuse control and invisible characters even when the shell could quote them.
pub fn posix_shell_path(path: &str) -> anyhow::Result<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    anyhow::ensure!(path.starts_with('/'), "The remote path must be absolute");
    anyhow::ensure!(
        !path
            .chars()
            .any(crate::diagnostic_text::approval_requires_escape),
        "The remote path contains invisible or control characters. Use it in the SFTP drawer."
    );
    if path
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-'))
    {
        return Ok(Cow::Borrowed(path));
    }
    Ok(Cow::Owned(quote(path)))
}

const SESSION_SETUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectionStep {
    OpeningTcp,
    OpeningJumpChannel,
    KeyExchange,
    Authenticating,
    OpeningSessionChannel,
    RequestingTerminal,
    PreparingRemoteProgram,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ConnectionProgress {
    /// Local monotonic time at the transport, before UI delivery or coalescing.
    #[serde(skip)]
    pub started_at: std::time::Instant,
    pub step: ConnectionStep,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// One-based ProxyJump index. A missing index identifies the destination.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump: Option<usize>,
}
