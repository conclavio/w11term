use super::*;
use std::{
    fs::File,
    io::{self, BufReader, Seek, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
};
use tokio::sync::oneshot;
use w11term::ssh::health::log_snapshot::{
    Header,
    bookmarks::{
        Change as BookmarkChange, Digest, LABEL_LIMIT, Source as BookmarkSource,
        Store as BookmarkStore, valid_label,
    },
    file::scan_snapshot,
    timeline_report::{
        Report,
        bundle::{self, Progress as BundleProgress},
    },
};

pub(super) const SCROLLBACK_LABEL: &str = "Save scrollback as text…";
pub(super) const COPY_PANE_IMAGE_LABEL: &str = "Copy pane as image";
pub(super) const SAVE_PANE_IMAGE_LABEL: &str = "Save pane image…";
pub(super) const COPY_VIEWPORT_LABEL: &str = "Copy visible pane text";
pub(super) const COMMAND_OUTPUT_LABEL: &str = "Save output…";
pub(super) const GROUP_REPORT_LABEL: &str = "Save results…";
pub(super) const GROUP_JSON_LABEL: &str = "Save results as JSON…";
pub(super) const GROUP_SHOWN_REPORT_LABEL: &str = "Save shown results…";
pub(super) const GROUP_SHOWN_JSON_LABEL: &str = "Save shown results as JSON…";

pub use w11term::control::SshGroupReportFormat as GroupReportFormat;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogSaveKind {
    Snapshot,
    BookmarkedSnapshot(NonZeroUsize),
    Matches,
    MatchContext,
}

impl LogSaveKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Snapshot => "Save log snapshot…",
            Self::BookmarkedSnapshot(_) => "Bookmark highlighted log line…",
            Self::Matches => "Save matches…",
            Self::MatchContext => "Save with context…",
        }
    }

    pub(super) fn is_snapshot(self) -> bool {
        matches!(self, Self::Snapshot | Self::BookmarkedSnapshot(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderComparisonTarget {
    pub pane: u64,
    pub generation: u64,
    pub serial: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    DockerFile,
    DockerUsageSnapshot,
    DockerUsageRecording,
    DockerUsageRecordingCheck,
    DockerUsageRecordingComparison,
    DockerUsageRecordingArchive,
    DockerUsageRecordingRegression,
    DockerUsageArchive,
    DockerUsageComparisonMarkdown,
    Scrollback(u64),
    MatchingLines(clipboard_paste::Origin, u64),
    FindValues(clipboard_paste::Origin, u64, w11term::search::ValueSet),
    CountTable {
        pane: u64,
        group: usize,
        changes: bool,
    },
    ScrollbackBookmarks,
    BookmarkRange,
    PaneImage(u64),
    PaneText(u64),
    PaneSelection(u64),
    PaneReference,
    CommandMatches(u64, u64),
    CommandOutput {
        pane: u64,
        command: u64,
        offer_markdown: bool,
    },
    CommandOutputDiff {
        reference_pane: u64,
        reference: u64,
        selected_pane: u64,
        selected: u64,
    },
    CommandOutputArchive,
    ScratchpadResults,
    ReplyMarkdown {
        incomplete: bool,
    },
    ScratchpadDifferences,
    ScratchpadExcerpt,
    OpenTerminalOutputs,
    OpenTerminalDifferences,
    DiagnosticTextDifferences,
    OpenTerminalOutput,
    OpenTerminalExcerpt,
    OpenTerminalExcerpts,
    WindowCommandHistory,
    HostGroupResults {
        submission: u64,
        format: GroupReportFormat,
        shown: bool,
    },
    HostGroupShownOutput(u64),
    HostGroupFiles,
    HostGroupDiff {
        submission: u64,
        reference: u64,
        selected: u64,
    },
    HostGroupRunDiff {
        baseline: u64,
        run: u64,
        pane: u64,
    },
    HostGroupRunComparison {
        baseline: u64,
        run: u64,
    },
    FolderComparison(FolderComparisonTarget),
    SyscallComparison,
    SyscallSummaryComparison,
    CpuComparison,
    TriageComparison,
    TriageComparisonBundle,
    PacketComparison,
    SftpTransferHistory,
    SshHostList,
    SshGroupDefinition,
    SshLoginReport(u64),
    SshLogSnapshot,
    SshBookmarkedLogSnapshot(NonZeroUsize),
    SshLogMatches,
    SshFilteredLog,
    SshLogMatchContext,
    SshLogBookmarkExcerpts,
    SshLogBookmarkFile,
    SftpLog {
        pane: u64,
        generation: u64,
        serial: u64,
        kind: LogSaveKind,
    },
    SshLogComparison,
    SshLogComparisonArchive,
    SshLogTimeline,
    SshLogTimelineMarkdown,
    SshLogSourceComparisonMarkdown,
    SshLogTimelineBundle,
    SshOomEvidence,
    SshHealthSnapshot,
    SshGroupHealth,
    SshGroupHealthRolloutSetup,
    SshGroupHealthCheck,
    SshGroupHealthWatch,
    SshGroupHealthWatchPolicyCheck,
    SshGroupHealthWatchComparisonArchive,
    SshGroupHealthWatchComparisonMarkdown,
    SshGroupHealthWatchShownHostsMarkdown,
    SshGroupHealthWatchHostHistoryComparison,
    SshProcessMemory(u32),
    SshProcessMemoryHistory(u32),
    SshProcessMemoryHistoryComparison,
    SshProcessMemoryHistoryComparisonMarkdown,
    SshProcessMemoryHistoryBudget,
    SshProcessMemoryComparison,
    SshProcessStorageHistory(u32),
    SshProcessStorageComparison,
    SshProcessStorageBudget,
    SshDiskTimingBudget,
    SshMemoryActivityBudget,
    SshProcessHandles {
        pid: u32,
        comparison: bool,
    },
    SshHealthHistory,
    SshHealthComparison,
    SshHealthIntervalComparison,
    SshHealthOomBudget,
    SshHealthComparisonArchive,
    SshHealthHistoryComparisonArchive,
    SshHealthHistoryComparisonMarkdown,
}

impl Subject {
    fn label(self) -> String {
        match self {
            Self::DockerFile => "Docker container file".into(),
            Self::DockerUsageSnapshot => "Docker usage snapshot".into(),
            Self::DockerUsageRecording => "Docker usage recording".into(),
            Self::DockerUsageRecordingCheck => "Docker budget report".into(),
            Self::DockerUsageRecordingComparison => "Docker recording comparison".into(),
            Self::DockerUsageRecordingArchive => "Docker recording comparison archive".into(),
            Self::DockerUsageRecordingRegression => "Docker regression verdict".into(),
            Self::DockerUsageArchive => "Docker usage comparison archive".into(),
            Self::DockerUsageComparisonMarkdown => "Docker usage comparison Markdown".into(),
            Self::Scrollback(pane) => format!("scrollback for pane {pane}"),
            Self::MatchingLines(origin, _) => format!("matching lines from pane {}", origin.pane),
            Self::FindValues(origin, _, w11term::search::ValueSet::Table) => {
                format!("capture table from pane {}", origin.pane)
            }
            Self::FindValues(origin, _, _) => format!("matching text from pane {}", origin.pane),
            Self::CountTable { changes: true, .. } => "Find count changes".into(),
            Self::CountTable { changes: false, .. } => "Find counts".into(),
            Self::ScrollbackBookmarks => "scrollback bookmarks".into(),
            Self::BookmarkRange => "bookmark range".into(),
            Self::PaneImage(pane) => format!("image of pane {pane}"),
            Self::PaneText(pane) => format!("visible text from pane {pane}"),
            Self::PaneSelection(pane) => format!("selection from pane {pane}"),
            Self::PaneReference => "pane text reference".into(),
            Self::CommandMatches(pane, _) => format!("matching output lines from pane {pane}"),
            Self::CommandOutput { pane, .. } => format!("command output from pane {pane}"),
            Self::CommandOutputDiff { .. } => "command output differences".into(),
            Self::CommandOutputArchive => "command output comparison".into(),
            Self::ScratchpadResults => "selected scratchpad results".into(),
            Self::ReplyMarkdown { incomplete: true } => "incomplete analysis reply".into(),
            Self::ReplyMarkdown { incomplete: false } => "analysis reply".into(),
            Self::ScratchpadDifferences => "scratchpad differences".into(),
            Self::ScratchpadExcerpt => "scratchpad excerpt".into(),
            Self::OpenTerminalOutputs => "selected Open Terminal outputs".into(),
            Self::OpenTerminalDifferences => "Open Terminal differences".into(),
            Self::DiagnosticTextDifferences => "diagnostic text differences".into(),
            Self::OpenTerminalOutput => "Open Terminal output".into(),
            Self::OpenTerminalExcerpt => "Open Terminal excerpt".into(),
            Self::OpenTerminalExcerpts => "kept Open Terminal excerpts".into(),
            Self::WindowCommandHistory => "command history results".into(),
            Self::HostGroupResults { format, shown, .. } => {
                let scope = if shown { "shown " } else { "" };
                let format = if format == GroupReportFormat::Json {
                    "JSON "
                } else {
                    ""
                };
                format!("{scope}SSH group {format}results")
            }
            Self::HostGroupShownOutput(_) => "shown SSH group output".into(),
            Self::HostGroupDiff { .. } => "SSH group differences".into(),
            Self::HostGroupRunDiff { .. } => "SSH group run differences".into(),
            Self::HostGroupRunComparison { .. } => "SSH group run comparison".into(),
            Self::HostGroupFiles => "SSH group file comparison".into(),
            Self::FolderComparison(_) => "folder comparison".into(),
            Self::SyscallComparison => "syscall comparison".into(),
            Self::SyscallSummaryComparison => "syscall summary comparison".into(),
            Self::CpuComparison => "CPU profile comparison".into(),
            Self::TriageComparison => "Linux triage comparison".into(),
            Self::TriageComparisonBundle => "Linux triage comparison bundle".into(),
            Self::PacketComparison => "packet capture comparison".into(),
            Self::SftpTransferHistory => "SFTP transfer history".into(),
            Self::SshHostList => "SSH host list".into(),
            Self::SshGroupDefinition => "SSH group definition".into(),
            Self::SshLoginReport(_) => "SSH login report".into(),
            Self::SshLogSnapshot
            | Self::SftpLog {
                kind: LogSaveKind::Snapshot,
                ..
            } => "SSH log snapshot".into(),
            Self::SshBookmarkedLogSnapshot(_)
            | Self::SftpLog {
                kind: LogSaveKind::BookmarkedSnapshot(_),
                ..
            } => "SSH log snapshot and bookmark".into(),
            Self::SshLogMatches
            | Self::SftpLog {
                kind: LogSaveKind::Matches,
                ..
            } => "SSH log matches".into(),
            Self::SshFilteredLog => "filtered SSH log lines".into(),
            Self::SshLogMatchContext
            | Self::SftpLog {
                kind: LogSaveKind::MatchContext,
                ..
            } => "SSH log matches with context".into(),
            Self::SshLogBookmarkExcerpts => "SSH log bookmark excerpts".into(),
            Self::SshLogBookmarkFile => "SSH log bookmarks".into(),
            Self::SshLogComparison => "SSH log comparison report".into(),
            Self::SshLogComparisonArchive => "SSH log comparison file".into(),
            Self::SshLogTimeline => "SSH log timeline".into(),
            Self::SshLogTimelineMarkdown => "SSH log timeline Markdown".into(),
            Self::SshLogSourceComparisonMarkdown => "SSH log source comparison Markdown".into(),
            Self::SshLogTimelineBundle => "portable SSH log timeline".into(),
            Self::SshOomEvidence => "SSH OOM evidence bundle".into(),
            Self::SshHealthSnapshot => "SSH Health snapshot".into(),
            Self::SshGroupHealth => "SSH group Health report".into(),
            Self::SshGroupHealthRolloutSetup => "SSH group Health rollout setup".into(),
            Self::SshGroupHealthCheck => "SSH group Health check report".into(),
            Self::SshGroupHealthWatch => "SSH group Health watch".into(),
            Self::SshGroupHealthWatchPolicyCheck => "SSH group Health watch recheck".into(),
            Self::SshGroupHealthWatchComparisonArchive => {
                "SSH group Health watch comparison archive".into()
            }
            Self::SshGroupHealthWatchComparisonMarkdown => {
                "SSH group Health watch comparison Markdown".into()
            }
            Self::SshGroupHealthWatchShownHostsMarkdown => {
                "Shown SSH group Health watch hosts Markdown".into()
            }
            Self::SshGroupHealthWatchHostHistoryComparison => {
                "SSH group Health watch host history comparison".into()
            }
            Self::SshProcessMemory(_) => "SSH process memory report".into(),
            Self::SshProcessMemoryHistory(_) => "SSH process memory history".into(),
            Self::SshProcessMemoryHistoryComparison => {
                "SSH process memory history comparison".into()
            }
            Self::SshProcessMemoryHistoryComparisonMarkdown => {
                "SSH process memory history comparison Markdown".into()
            }
            Self::SshProcessMemoryHistoryBudget => "SSH process memory budget report".into(),
            Self::SshProcessMemoryComparison => "SSH process memory comparison".into(),
            Self::SshProcessStorageHistory(_) => "SSH process storage I/O history".into(),
            Self::SshProcessStorageComparison => "SSH process storage I/O comparison".into(),
            Self::SshProcessStorageBudget => "SSH process storage I/O budget report".into(),
            Self::SshDiskTimingBudget => "SSH disk timing budget report".into(),
            Self::SshMemoryActivityBudget => "SSH memory activity budget report".into(),
            Self::SshProcessHandles { comparison, .. } => if comparison {
                "open-handle comparison"
            } else {
                "open-handle snapshot"
            }
            .into(),
            Self::SshHealthHistory => "SSH Health history".into(),
            Self::SshHealthComparison => "SSH Health comparison".into(),
            Self::SshHealthIntervalComparison => "SSH Health interval comparison".into(),
            Self::SshHealthOomBudget => "SSH Health OOM budget report".into(),
            Self::SshHealthComparisonArchive => "SSH Health comparison file".into(),
            Self::SshHealthHistoryComparisonArchive => "SSH Health history comparison".into(),
            Self::SshHealthHistoryComparisonMarkdown => {
                "SSH Health history comparison Markdown".into()
            }
        }
    }

    fn picker(self) -> Option<file_picker::Purpose> {
        Some(match self {
            Self::DockerFile => return None,
            Self::DockerUsageSnapshot => file_picker::Purpose::DockerUsageSnapshot,
            Self::DockerUsageRecording => file_picker::Purpose::DockerUsageRecording,
            Self::DockerUsageRecordingCheck => file_picker::Purpose::DockerUsageRecordingCheck,
            Self::DockerUsageRecordingComparison => {
                file_picker::Purpose::DockerUsageRecordingComparison
            }
            Self::DockerUsageRecordingArchive => file_picker::Purpose::DockerUsageRecordingArchive,
            Self::DockerUsageRecordingRegression => {
                file_picker::Purpose::DockerUsageRecordingRegression
            }
            Self::DockerUsageArchive => file_picker::Purpose::DockerUsageArchive,
            Self::DockerUsageComparisonMarkdown => {
                file_picker::Purpose::DockerUsageComparisonMarkdown
            }
            Self::Scrollback(_) => file_picker::Purpose::Scrollback,
            Self::MatchingLines(origin, _) => {
                file_picker::Purpose::MatchingLines(format!("pane-{}-matches.txt", origin.pane))
            }
            Self::FindValues(origin, _, set) => {
                let name = match set {
                    w11term::search::ValueSet::All(0) => "values".to_owned(),
                    w11term::search::ValueSet::Unique(0) => "unique-values".to_owned(),
                    w11term::search::ValueSet::All(group) => format!("group-{group}"),
                    w11term::search::ValueSet::Unique(group) => format!("unique-group-{group}"),
                    w11term::search::ValueSet::Counts(0) => "match-counts".to_owned(),
                    w11term::search::ValueSet::Counts(group) => format!("group-{group}-counts"),
                    w11term::search::ValueSet::Table => {
                        return Some(file_picker::Purpose::CaptureTable(format!(
                            "pane-{}-captures.tsv",
                            origin.pane
                        )));
                    }
                };
                file_picker::Purpose::FindValues(format!("pane-{}-{name}.txt", origin.pane))
            }
            Self::CountTable {
                pane,
                group,
                changes,
            } => {
                let scope = if group == 0 {
                    "matches".to_owned()
                } else {
                    format!("group-{group}")
                };
                let suffix = if changes { "count-changes" } else { "counts" };
                file_picker::Purpose::FindValues(format!("pane-{pane}-{scope}-{suffix}.txt"))
            }
            Self::ScrollbackBookmarks => file_picker::Purpose::ScrollbackBookmarks,
            Self::BookmarkRange => file_picker::Purpose::BookmarkRange,
            Self::PaneImage(_) => file_picker::Purpose::PaneImage,
            Self::PaneText(_) => file_picker::Purpose::PaneText,
            Self::PaneSelection(_) => file_picker::Purpose::PaneSelection,
            Self::PaneReference => file_picker::Purpose::PaneReference,
            Self::CommandMatches(pane, command) => file_picker::Purpose::CommandOutput {
                suggestion: format!("pane-{pane}-command-{command}-matches.txt"),
                offer_markdown: false,
            },
            Self::CommandOutput {
                pane,
                command,
                offer_markdown,
            } => file_picker::Purpose::CommandOutput {
                suggestion: format!("pane-{pane}-command-{command}.txt"),
                offer_markdown,
            },
            Self::CommandOutputDiff {
                reference_pane,
                reference,
                selected_pane,
                selected,
            } => file_picker::Purpose::CommandOutputDiff(format!(
                "command-diff-{reference_pane}-{reference}-to-{selected_pane}-{selected}.txt"
            )),
            Self::CommandOutputArchive => file_picker::Purpose::CommandOutputArchive,
            Self::ScratchpadResults => file_picker::Purpose::ScratchpadResults,
            Self::ReplyMarkdown { incomplete } => {
                file_picker::Purpose::ReplyMarkdown { incomplete }
            }
            Self::ScratchpadDifferences => file_picker::Purpose::ScratchpadDifferences,
            Self::ScratchpadExcerpt => file_picker::Purpose::ScratchpadExcerpt,
            Self::OpenTerminalOutputs => file_picker::Purpose::OpenTerminalOutputs,
            Self::OpenTerminalDifferences => file_picker::Purpose::OpenTerminalDifferences,
            Self::DiagnosticTextDifferences => file_picker::Purpose::DiagnosticTextDifferences,
            Self::OpenTerminalOutput => file_picker::Purpose::OpenTerminalOutput,
            Self::OpenTerminalExcerpt => file_picker::Purpose::OpenTerminalExcerpt,
            Self::OpenTerminalExcerpts => file_picker::Purpose::OpenTerminalExcerpts,
            Self::WindowCommandHistory => file_picker::Purpose::WindowCommandHistory,
            Self::HostGroupResults {
                submission,
                format,
                shown,
            } => {
                let scope = if shown { "-shown" } else { "" };
                let stem = format!("ssh-group-submission-{submission}{scope}");
                match format {
                    GroupReportFormat::Text => {
                        file_picker::Purpose::GroupReport(format!("{stem}.txt"))
                    }
                    GroupReportFormat::Json => {
                        file_picker::Purpose::GroupJsonReport(format!("{stem}.json"))
                    }
                }
            }
            Self::HostGroupShownOutput(submission) => file_picker::Purpose::GroupOutputExcerpt(
                format!("ssh-group-output-excerpt-{submission}.txt"),
            ),
            Self::HostGroupDiff {
                submission,
                reference,
                selected,
            } => file_picker::Purpose::GroupOutputDiff(format!(
                "ssh-group-diff-{submission}-{reference}-to-{selected}.txt"
            )),
            Self::HostGroupRunDiff {
                baseline,
                run,
                pane,
            } => file_picker::Purpose::GroupOutputDiff(format!(
                "ssh-group-run-diff-{baseline}-to-{run}-pane-{pane}.txt"
            )),
            Self::HostGroupFiles => file_picker::Purpose::GroupFileComparison,
            Self::HostGroupRunComparison { baseline, run } => {
                file_picker::Purpose::GroupRunComparison(format!(
                    "ssh-group-run-comparison-{baseline}-to-{run}.json"
                ))
            }
            Self::FolderComparison(_) => file_picker::Purpose::FolderComparison,
            Self::SyscallComparison => file_picker::Purpose::SyscallComparison,
            Self::SyscallSummaryComparison => file_picker::Purpose::SyscallSummaryComparison,
            Self::CpuComparison => file_picker::Purpose::CpuComparison,
            Self::TriageComparison => file_picker::Purpose::TriageComparison,
            Self::TriageComparisonBundle => file_picker::Purpose::TriageComparisonBundle,
            Self::PacketComparison => file_picker::Purpose::PacketComparison,
            Self::SftpTransferHistory => file_picker::Purpose::SftpTransferHistory,
            Self::SshHostList => file_picker::Purpose::SshHostList,
            Self::SshGroupDefinition => file_picker::Purpose::SshGroupDefinition,
            Self::SshLoginReport(sequence) => {
                file_picker::Purpose::SshLoginReport(format!("ssh-login-results-{sequence}.txt"))
            }
            Self::SshLogSnapshot
            | Self::SftpLog {
                kind: LogSaveKind::Snapshot,
                ..
            } => file_picker::Purpose::SshLogSnapshot,
            Self::SshBookmarkedLogSnapshot(line)
            | Self::SftpLog {
                kind: LogSaveKind::BookmarkedSnapshot(line),
                ..
            } => file_picker::Purpose::SshBookmarkedLogSnapshot(line),
            Self::SshLogMatches
            | Self::SftpLog {
                kind: LogSaveKind::Matches,
                ..
            } => file_picker::Purpose::SshLogMatches,
            Self::SshFilteredLog => file_picker::Purpose::SshFilteredLog,
            Self::SshLogMatchContext
            | Self::SftpLog {
                kind: LogSaveKind::MatchContext,
                ..
            } => file_picker::Purpose::SshLogMatchContext,
            Self::SshLogBookmarkExcerpts => file_picker::Purpose::SshLogBookmarkExcerpts,
            Self::SshLogBookmarkFile => file_picker::Purpose::SshLogBookmarkFile { save: true },
            Self::SshLogComparison => file_picker::Purpose::SshLogComparison,
            Self::SshLogComparisonArchive => file_picker::Purpose::SshLogComparisonArchive,
            Self::SshLogTimeline => file_picker::Purpose::SshLogTimeline,
            Self::SshLogTimelineMarkdown => file_picker::Purpose::SshLogTimelineMarkdown,
            Self::SshLogSourceComparisonMarkdown => {
                file_picker::Purpose::SshLogSourceComparisonMarkdown
            }
            Self::SshLogTimelineBundle => file_picker::Purpose::SshLogTimelineBundle,
            Self::SshOomEvidence => file_picker::Purpose::SshOomEvidence,
            Self::SshHealthSnapshot => file_picker::Purpose::SshHealthSnapshot,
            Self::SshGroupHealth => file_picker::Purpose::SshGroupHealth,
            Self::SshGroupHealthRolloutSetup => file_picker::Purpose::SshGroupHealthRolloutSetup,
            Self::SshGroupHealthCheck => file_picker::Purpose::SshGroupHealthCheck,
            Self::SshGroupHealthWatch => file_picker::Purpose::SshGroupHealthWatch,
            Self::SshGroupHealthWatchPolicyCheck => {
                file_picker::Purpose::SshGroupHealthWatchPolicyCheck
            }
            Self::SshGroupHealthWatchComparisonArchive => {
                file_picker::Purpose::SshGroupHealthWatchComparisonArchive
            }
            Self::SshGroupHealthWatchComparisonMarkdown => {
                file_picker::Purpose::SshGroupHealthWatchComparisonMarkdown
            }
            Self::SshGroupHealthWatchShownHostsMarkdown => {
                file_picker::Purpose::SshGroupHealthWatchShownHostsMarkdown
            }
            Self::SshGroupHealthWatchHostHistoryComparison => {
                file_picker::Purpose::SshGroupHealthWatchHostHistoryComparison
            }
            Self::SshProcessMemory(pid) => {
                file_picker::Purpose::SshProcessMemory(format!("ssh-process-memory-{pid}.json"))
            }
            Self::SshProcessMemoryHistory(pid) => file_picker::Purpose::SshProcessMemoryHistory(
                format!("ssh-process-memory-history-{pid}.json"),
            ),
            Self::SshProcessMemoryHistoryComparison => {
                file_picker::Purpose::SshProcessMemoryHistoryComparison
            }
            Self::SshProcessMemoryHistoryComparisonMarkdown => {
                file_picker::Purpose::SshProcessMemoryHistoryComparisonMarkdown
            }
            Self::SshProcessMemoryHistoryBudget => {
                file_picker::Purpose::SshProcessMemoryHistoryBudget
            }
            Self::SshProcessMemoryComparison => file_picker::Purpose::SshProcessMemoryComparison,
            Self::SshProcessStorageHistory(pid) => file_picker::Purpose::SshProcessStorageHistory(
                format!("ssh-process-storage-{pid}.json"),
            ),
            Self::SshProcessStorageComparison => file_picker::Purpose::SshProcessStorageComparison,
            Self::SshProcessStorageBudget => file_picker::Purpose::SshProcessStorageBudget,
            Self::SshDiskTimingBudget => file_picker::Purpose::SshDiskTimingBudget,
            Self::SshMemoryActivityBudget => file_picker::Purpose::SshMemoryActivityBudget,
            Self::SshProcessHandles { pid, comparison } => {
                let kind = if comparison { "comparison" } else { "snapshot" };
                file_picker::Purpose::SshProcessHandles(format!("ssh-handles-{kind}-{pid}.json"))
            }
            Self::SshHealthHistory => file_picker::Purpose::SshHealthHistory,
            Self::SshHealthComparison => file_picker::Purpose::SshHealthComparison,
            Self::SshHealthIntervalComparison => file_picker::Purpose::SshHealthIntervalComparison,
            Self::SshHealthOomBudget => file_picker::Purpose::SshHealthOomBudget,
            Self::SshHealthComparisonArchive => file_picker::Purpose::SshHealthComparisonArchive,
            Self::SshHealthHistoryComparisonArchive => {
                file_picker::Purpose::SshHealthHistoryComparisonArchive
            }
            Self::SshHealthHistoryComparisonMarkdown => {
                file_picker::Purpose::SshHealthHistoryComparisonMarkdown
            }
        })
    }
}

#[derive(Default)]
pub(super) struct Export {
    pub pending: Option<Subject>,
    pub status: Option<String>,
    pub bundle_job: Option<timeline_bundle_job::Job>,
    folder_feedback: Option<(FolderComparisonTarget, String)>,
}

pub enum Action {
    StartScrollback(Option<u64>),
    StartPaneImage(Option<u64>, ImageDestination),
    CopyPaneText(Option<clipboard_paste::Origin>, PaneTextFormat),
    SaveFolderComparison(FolderComparisonTarget),
    CopiedPane(Subject, Result<bool, String>),
    Captured(Subject, Result<String, String>),
    Finished(Subject, Result<Option<SavedFile>, String>),
    BundleProgress(Arc<timeline_bundle_job::Worker>, BundleProgress),
    CancelBundle(Arc<timeline_bundle_job::Worker>),
    Dismiss,
}

pub struct SavedFile {
    path: PathBuf,
    bookmark_error: Option<String>,
}

struct StagedBookmark {
    source: BookmarkSource,
    digest: Digest,
    line: NonZeroUsize,
    label: String,
}

impl StagedBookmark {
    fn read(
        file: &mut File,
        path: &Path,
        line: NonZeroUsize,
        label: String,
    ) -> anyhow::Result<Self> {
        file.rewind()?;
        let header = Header::read(&mut BufReader::new(&mut *file))?;
        let digest = scan_snapshot(file, header.body_offset, || Ok(()), |_| Ok(()))?;
        Ok(Self {
            source: BookmarkSource::snapshot(path.to_owned(), &header),
            digest,
            line,
            label,
        })
    }

    fn register(self) -> anyhow::Result<()> {
        let store = BookmarkStore::user()?;
        // Publishing a byte-identical capture verifies this location for its existing bookmarks.
        store.open(&self.digest, Some(&self.source))?;
        store.update(
            &self.digest,
            BookmarkChange::Save {
                line: self.line.get(),
                label: self.label,
            },
            Some(&self.source),
        )?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageDestination {
    Clipboard,
    File,
}

impl ImageDestination {
    pub(super) fn from_label(label: &str) -> Option<Self> {
        match label {
            COPY_PANE_IMAGE_LABEL => Some(Self::Clipboard),
            SAVE_PANE_IMAGE_LABEL => Some(Self::File),
            _ => None,
        }
    }
}

enum PaneClipboard {
    Text(String),
    Image(image::RgbaImage),
}

impl TerminalApp {
    pub(super) fn handle_text_export(&mut self, action: Action, context: &ComponentContext<Self>) {
        match action {
            Action::SaveFolderComparison(target) if self.export.pending.is_none() => {
                self.save_folder_comparison(target, context);
            }
            Action::StartPaneImage(Some(pane), destination) if self.export.pending.is_none() => {
                self.export_pane_image(pane, destination, context);
            }
            Action::CopyPaneText(Some(origin), format)
                if self.export.pending.is_none() && self.paste_origin() == Some(origin) =>
            {
                let pane = origin.pane;
                let subject = Subject::PaneText(pane);
                if let Some(frame) = self.export_frame(pane, subject)
                    && frame.connection_generation == origin.connection
                {
                    self.copy_pane(
                        subject,
                        move || {
                            let text = w11term::terminal::viewport_text(&frame)
                                .map_err(anyhow::Error::msg)?;
                            anyhow::ensure!(!text.is_empty(), "The viewport contains no text");
                            Ok(PaneClipboard::Text(match format {
                                PaneTextFormat::Plain => text,
                                PaneTextFormat::Markdown => {
                                    keyboard_copy::selection_markdown(&text)?
                                }
                            }))
                        },
                        context,
                    );
                }
            }
            Action::CopiedPane(subject, result) if self.export.pending == Some(subject) => {
                self.export.pending = None;
                self.export.status = Some(match result {
                    Ok(true) => format!("Copied {} to the clipboard", subject.label()),
                    Ok(false) => format!("Clipboard changed while capturing {}", subject.label()),
                    Err(error) => format!("Could not copy {}. {error}", subject.label()),
                });
            }
            Action::StartScrollback(Some(pane)) if self.export.pending.is_none() => {
                // Use the pane named by the rendered action. Never resolve the active pane again.
                let live = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id));
                let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = live
                else {
                    self.export.status = Some(format!("Pane {pane} is no longer in this window."));
                    return;
                };
                let (reply, result) = oneshot::channel();
                if tab
                    .session
                    .input
                    .send(Command::ExportText {
                        generation: None,
                        reply,
                    })
                    .is_err()
                {
                    self.export.status = Some(format!(
                        "Pane {pane} has stopped. Its scrollback is unavailable."
                    ));
                    return;
                }
                self.capture_text_export(
                    Subject::Scrollback(pane),
                    move || {
                        result
                            .blocking_recv()
                            .map_err(|_| "The terminal stopped during capture".to_owned())
                            .and_then(|text| text.map_err(str::to_owned))
                    },
                    context,
                );
            }
            Action::Captured(subject, result) if self.export.pending == Some(subject) => {
                match result {
                    Ok(text) => self.save_export(
                        subject,
                        None,
                        move |file, _| file.write_all(text.as_bytes()),
                        context,
                    ),
                    Err(error) => {
                        self.restore_find_after_export(subject, context);
                        self.export.finish(subject, Err(error));
                    }
                }
            }
            Action::Finished(subject, result) if self.export.pending == Some(subject) => {
                use w11term::diagnostic_history::Kind;
                let artifact = match subject {
                    Subject::DockerUsageSnapshot => Some(Kind::DockerUsageSnapshot),
                    Subject::DockerUsageRecording => Some(Kind::DockerUsageRecording),
                    Subject::DockerUsageRecordingArchive => Some(Kind::DockerUsageRecordingArchive),
                    Subject::DockerUsageArchive => Some(Kind::DockerUsageArchive),
                    Subject::SshHealthSnapshot => Some(Kind::HealthSnapshot),
                    Subject::SshGroupHealth => Some(Kind::GroupHealthReport),
                    Subject::SshGroupHealthRolloutSetup => Some(Kind::GroupHealthRolloutSetup),
                    Subject::SshGroupHealthCheck => Some(Kind::GroupHealthCheck),
                    Subject::SshGroupHealthWatch => Some(Kind::GroupHealthWatch),
                    Subject::SshGroupHealthWatchComparisonArchive => {
                        Some(Kind::GroupHealthWatchComparison)
                    }
                    Subject::SshProcessMemory(_) => Some(Kind::HealthProcessMemory),
                    Subject::SshProcessMemoryHistory(_) => Some(Kind::HealthProcessMemoryHistory),
                    Subject::SshProcessMemoryHistoryComparison => {
                        Some(Kind::HealthProcessMemoryHistoryComparison)
                    }
                    Subject::SshProcessMemoryComparison => {
                        Some(Kind::HealthProcessMemoryComparison)
                    }
                    Subject::SshProcessStorageHistory(_) => Some(Kind::HealthProcessStorageHistory),
                    Subject::SshProcessStorageComparison => {
                        Some(Kind::HealthProcessStorageComparison)
                    }
                    Subject::SshProcessHandles { .. } => Some(Kind::HealthProcessHandles),
                    Subject::SshHealthComparisonArchive => Some(Kind::HealthComparison),
                    Subject::SshHealthHistoryComparisonArchive => {
                        Some(Kind::HealthHistoryComparison)
                    }
                    Subject::SshHealthHistory => Some(Kind::HealthHistory),
                    Subject::SshLogSnapshot
                    | Subject::SshBookmarkedLogSnapshot(_)
                    | Subject::SftpLog {
                        kind: LogSaveKind::Snapshot | LogSaveKind::BookmarkedSnapshot(_),
                        ..
                    } => Some(Kind::HealthLog),
                    Subject::SshLogComparisonArchive => Some(Kind::HealthLogComparison),
                    Subject::SshLogTimeline => Some(Kind::HealthLogTimeline),
                    Subject::SshOomEvidence => Some(Kind::HealthOomEvidence),
                    Subject::TriageComparisonBundle => Some(Kind::TriageComparisonBundle),
                    _ => None,
                };
                if let (Some(kind), Ok(Some(saved))) = (artifact, &result) {
                    self.remember_diagnostic(kind, [saved.path.clone()], context);
                }
                self.restore_find_after_export(subject, context);
                if matches!(subject, Subject::CountTable { .. }) {
                    let notice = match &result {
                        Ok(Some(_)) => "Listed rows saved",
                        Ok(None) => "Save canceled",
                        Err(_) => "Could not save listed rows",
                    };
                    self.finish_count_export(subject, notice, context);
                }
                if matches!(
                    subject,
                    Subject::ScrollbackBookmarks | Subject::BookmarkRange
                ) {
                    let message = match (subject, &result) {
                        (Subject::BookmarkRange, Ok(Some(_))) => "Bookmark range saved",
                        (Subject::BookmarkRange, Ok(None)) => "Bookmark range save canceled",
                        (Subject::BookmarkRange, Err(_)) => "Could not save bookmark range.",
                        (_, Ok(Some(_))) => "Bookmarks saved",
                        (_, Ok(None)) => "Bookmark save canceled",
                        (_, Err(_)) => "Could not save bookmarks.",
                    };
                    self.finish_bookmark_export(subject, message, context);
                }
                self.export.finish(subject, result);
                if let Subject::SftpLog {
                    pane,
                    generation,
                    serial,
                    ..
                } = subject
                {
                    self.finish_sftp_log_export(
                        pane,
                        generation,
                        serial,
                        self.export.status.clone(),
                        context,
                    );
                }
            }
            Action::BundleProgress(worker, progress) => {
                if let Some(job) = &mut self.export.bundle_job {
                    job.update(&worker, progress);
                }
            }
            Action::CancelBundle(worker) => {
                if let Some(job) = &self.export.bundle_job {
                    job.cancel(&worker);
                }
            }
            Action::Dismiss => {
                self.export.status = None;
                self.export.folder_feedback = None;
            }
            _ => {}
        }
    }

    fn export_pane_image(
        &mut self,
        pane: u64,
        destination: ImageDestination,
        context: &ComponentContext<Self>,
    ) {
        let subject = Subject::PaneImage(pane);
        let Some(frame) = self.export_frame(pane, subject) else {
            return;
        };
        // Freeze the displayed viewport and appearance before showing the Save dialog.
        let font_size = self
            .tab_for_pane(pane)
            .and_then(|id| match &self.tabs.get(id)?.page {
                Page::Terminal(tab) => tab.font_size_override(),
                _ => None,
            });
        let mut appearance = self.appearance.read().unwrap().clone();
        if let Some(font_size) = font_size {
            appearance.font_size = font_size;
        }
        let render = move || crate::renderer::render_grid(&frame, frame.size, &appearance);
        match destination {
            ImageDestination::File => self.begin_text_export(
                subject,
                move |file| {
                    crate::renderer::write_grid_png(file, render().map_err(io::Error::other)?)
                },
                context,
            ),
            ImageDestination::Clipboard => {
                self.copy_pane(subject, move || render().map(PaneClipboard::Image), context)
            }
        }
    }

    fn export_frame(
        &mut self,
        pane: u64,
        subject: Subject,
    ) -> Option<Arc<w11term::terminal::Snapshot>> {
        let frame = self
            .tab_for_pane(pane)
            .and_then(|id| match &self.tabs.get(id)?.page {
                Page::Terminal(tab) if !tab.browsing_sessions() && !tab.device_busy => {
                    Some(tab.session.frames.load())
                }
                _ => None,
            });
        if frame.is_none() {
            self.export.status = Some(format!("The {} is unavailable", subject.label()));
        }
        frame
    }

    fn copy_pane(
        &mut self,
        subject: Subject,
        capture: impl FnOnce() -> anyhow::Result<PaneClipboard> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.export.pending = Some(subject);
        self.export.status = None;
        let sequence = w11term::clipboard::sequence();
        context.spawn_background_with_rejection(
            move |cancel| {
                let copy = || -> anyhow::Result<bool> {
                    if cancel.is_cancelled() {
                        return Ok(false);
                    }
                    let contents = capture()?;
                    if cancel.is_cancelled() {
                        return Ok(false);
                    }
                    match contents {
                        PaneClipboard::Text(text) => {
                            w11term::clipboard::try_write_if_sequence(&text, sequence)
                        }
                        PaneClipboard::Image(grid) => {
                            w11term::clipboard::write_image_if_sequence(grid, sequence)
                        }
                    }
                };
                Message::Export(Action::CopiedPane(
                    subject,
                    copy().map_err(|error| format!("{error:#}")),
                ))
            },
            Message::Export(Action::CopiedPane(
                subject,
                Err("Pane capture is unavailable".into()),
            )),
        );
    }

    pub(super) fn export_command_output(
        &mut self,
        pane: u64,
        entry: &Arc<wezterm_term::CompletedCommand>,
        context: &ComponentContext<Self>,
    ) {
        use command_history::CopyPart;
        if self.export.pending.is_some() || entry.output.is_err() {
            return;
        }
        let subject = Subject::CommandOutput {
            pane,
            command: entry.id,
            offer_markdown: CopyPart::Markdown.available(entry, false),
        };
        // Freeze the exact capture while the dialog is open. Format it on the
        // worker only after the user chooses to include the command.
        let entry = Arc::clone(entry);
        self.begin_export(
            subject,
            None,
            move |file, selection| {
                let part = if selection.command_markdown {
                    CopyPart::Markdown
                } else {
                    CopyPart::Output
                };
                let text = part.text(&entry).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "Missing command or output")
                })?;
                file.write_all(text.as_bytes())
            },
            context,
        );
    }

    pub(super) fn begin_timeline_bundle_export(
        &mut self,
        report: Arc<Report>,
        context: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let sender = context.sender();
        let job = timeline_bundle_job::Job::new(timeline_bundle_job::Kind::Save).with_updates(
            move |worker, progress| {
                sender.send(Message::Export(Action::BundleProgress(worker, progress)));
            },
        );
        let worker = job.worker();
        self.export.bundle_job = Some(job);
        self.begin_export(
            Subject::SshLogTimelineBundle,
            None,
            move |file, selection| {
                let store = selection
                    .include_log_bookmarks
                    .then(BookmarkStore::user)
                    .transpose()
                    .map_err(io::Error::other)?;
                bundle::pack_reporting_with_bookmarks(
                    &mut io::BufWriter::new(file),
                    report.as_ref().clone(),
                    worker.token(),
                    store.as_ref(),
                    |progress| worker.observe(progress),
                )
                .map_err(|error| io::Error::other(format!("{error:#}")))
            },
            context,
        );
    }

    fn restore_find_after_export(&self, subject: Subject, context: &ComponentContext<Self>) {
        if let Subject::MatchingLines(origin, epoch) | Subject::FindValues(origin, epoch, _) =
            subject
            && self.paste_origin() == Some(origin)
            && let Some(id) = self.tabs.active_id()
        {
            context.sender().send(Message::FindFocus(id, epoch, 0));
        }
    }

    // Finish reading before opening the Save dialog so changes to the
    // terminal while choosing a path cannot alter the file.
    pub(super) fn capture_text_export(
        &mut self,
        subject: Subject,
        capture: impl FnOnce() -> Result<String, String> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        self.export.pending = Some(subject);
        self.export.status = None;
        context.spawn_background_with_rejection(
            move |_| Message::Export(Action::Captured(subject, capture())),
            Message::Export(Action::Finished(
                subject,
                Err("Text capture is unavailable".into()),
            )),
        );
    }

    pub(super) fn begin_text_export(
        &mut self,
        subject: Subject,
        write: impl FnOnce(&mut File) -> io::Result<()> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.begin_export(subject, None, move |file, _| write(file), context);
    }

    pub(super) fn begin_docker_file_export(
        &mut self,
        suggestion: String,
        write: impl FnOnce(&mut File) -> io::Result<()> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.begin_export(
            Subject::DockerFile,
            Some(file_picker::Purpose::SaveDockerFile(suggestion)),
            move |file, _| write(file),
            context,
        );
    }

    pub(super) fn begin_comparison_export(
        &mut self,
        subject: Subject,
        write: impl FnOnce(&mut File, file_picker::ComparisonFormat) -> io::Result<()> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.begin_export(
            subject,
            None,
            move |file, selection| {
                let format = selection.comparison_format.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "No comparison file type selected",
                    )
                })?;
                write(file, format)
            },
            context,
        );
    }

    fn begin_export(
        &mut self,
        subject: Subject,
        picker: Option<file_picker::Purpose>,
        write: impl FnOnce(&mut File, &file_picker::Selection) -> io::Result<()> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        self.export.pending = Some(subject);
        self.export.status = None;
        if let Subject::FolderComparison(_) = subject {
            self.export.folder_feedback = None;
        }
        self.save_export(subject, picker, write, context);
    }

    fn save_export(
        &mut self,
        subject: Subject,
        picker: Option<file_picker::Purpose>,
        write: impl FnOnce(&mut File, &file_picker::Selection) -> io::Result<()> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        let Some(owner) = self.keyboard.hwnd() else {
            return self
                .export
                .finish(subject, Err("The window is unavailable".into()));
        };
        let owner = owner.0 as usize;
        context.spawn_background_with_rejection(
            move |cancel| {
                let save = || -> anyhow::Result<Option<SavedFile>> {
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    let purpose = picker
                        .or_else(|| subject.picker())
                        .context("This capture does not use a file picker")?;
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    let bookmark = if let Subject::SshBookmarkedLogSnapshot(line)
                    | Subject::SftpLog {
                        kind: LogSaveKind::BookmarkedSnapshot(line),
                        ..
                    } = subject
                    {
                        let label = file
                            .log_bookmark_name
                            .as_ref()
                            .filter(|name| valid_label(name))
                            .with_context(|| {
                                format!("Enter a bookmark name of up to {LABEL_LIMIT} characters")
                            })?;
                        Some((line, label.clone()))
                    } else {
                        None
                    };
                    let mut staged = None;
                    let stage = |output: &mut File| {
                        write(output, &file)?;
                        if let Some((line, label)) = bookmark {
                            staged = Some(
                                StagedBookmark::read(output, &file.path, line, label)
                                    .map_err(io::Error::other)?,
                            );
                        }
                        Ok::<_, io::Error>(())
                    };
                    if subject == Subject::DockerFile {
                        w11term::sftp::export_editor_file(&file.path, |output| {
                            stage(output)?;
                            anyhow::ensure!(!cancel.is_cancelled(), "Container file save canceled");
                            Ok(())
                        })?;
                    } else {
                        w11term::transcript::save_with(&file.path, file.overwrite, stage)?;
                    }
                    let bookmark_error = staged
                        .and_then(|bookmark| bookmark.register().err())
                        .map(|error| format!("{error:#}"));
                    Ok(Some(SavedFile {
                        path: file.path,
                        bookmark_error,
                    }))
                };
                Message::Export(Action::Finished(
                    subject,
                    save().map_err(|e| format!("{e:#}")),
                ))
            },
            Message::Export(Action::Finished(
                subject,
                Err("File picker unavailable".into()),
            )),
        );
    }
}

impl Export {
    pub(super) fn folder_status(&self, target: FolderComparisonTarget) -> Option<&str> {
        self.folder_feedback
            .as_ref()
            .filter(|(reported, _)| *reported == target)
            .map(|(_, message)| message.as_str())
    }

    fn finish(&mut self, subject: Subject, result: Result<Option<SavedFile>, String>) {
        self.pending = None;
        if subject == Subject::SshLogTimelineBundle
            && self.bundle_job.take().is_some_and(|job| job.canceled())
        {
            self.status = Some("Portable timeline save canceled".into());
            return;
        }
        self.status = match result {
            Ok(Some(SavedFile {
                path,
                bookmark_error: Some(error),
            })) => Some(format!(
                "Saved SSH log snapshot to {}. Could not save its bookmark. {error}",
                path.display(),
            )),
            Ok(Some(saved)) => Some(format!(
                "Saved {} to {}",
                subject.label(),
                saved.path.display()
            )),
            Ok(None) => None,
            Err(error) => Some(format!("Could not save {}. {error}", subject.label())),
        };
        if let Subject::FolderComparison(target) = subject {
            self.folder_feedback = self.status.clone().map(|status| (target, status));
        }
    }
}
