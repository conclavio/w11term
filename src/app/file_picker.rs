use crate::workspace_window::shortcut::WindowOptions;
use anyhow::{Context, Result, anyhow};
mod shortcut;
mod suggestion;
use std::{
    cell::RefCell,
    ffi::OsString,
    num::NonZeroUsize,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
};
use suggestion::Suggestion;
pub(super) use suggestion::save_companion;
use w11term::diagnostic_history::Kind;
use w11term::profiles::SftpStartFolder;
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        Storage::FileSystem::GetDriveTypeW,
        System::Com::*,
        UI::Shell::*,
    },
    core::{self as wincore, HRESULT, Interface, PCWSTR, Ref, implement, w},
};

const INCLUDE_LOG_BOOKMARKS: u32 = 0x4b10;
const LOG_BOOKMARK_GROUP: u32 = 0x4b11;
const LOG_BOOKMARK_NAME: u32 = 0x4b12;

pub(super) enum Purpose {
    KeyboardShortcuts {
        save: bool,
    },
    UploadFiles,
    UploadFolder,
    CompareLocalFile,
    CompareLocalFolder,
    RecoverEditorCopy(PathBuf),
    ImportEditorCopy,
    SaveEditorCopy(String),
    SaveEditorComparison,
    SavePaneComparison,
    OpenFolderComparisonReport,
    OpenDeploymentEvidence,
    OpenDeploymentComparison {
        after: bool,
    },
    SaveDeploymentEvidence,
    DeploymentComparisonBundle {
        save: bool,
    },
    OpenFolderCheckPolicy,
    SaveFolderCheckPolicy,
    DeploymentSettings {
        save: bool,
    },
    DeploymentSettingsPackage {
        save: bool,
    },
    SaveDeploymentSettingsComparison,
    FileComparisonArchive {
        save: bool,
    },
    FolderReferenceArchive {
        save: bool,
    },
    SshConfig(PathBuf),
    DotfilesBundle(PathBuf),
    DotfileFragment(PathBuf),
    PrivatePageMarkdown,
    DiagnosticText,
    SavePrivatePageMarkdown(String),
    WorkspaceFile {
        save: bool,
    },
    WindowsShortcut(String, WindowOptions),
    SaveDotfilesBundle {
        current: PathBuf,
        suggestion: String,
    },
    RolloutReceipt {
        current: PathBuf,
        kind: RolloutReceiptKind,
        save: bool,
    },
    ToolBundle(PathBuf),
    ToolExecutable(PathBuf),
    SaveToolBundle {
        current: PathBuf,
        suggestion: String,
    },
    OpenSshHostList,
    OpenSshGroupDefinition,
    SshIdentity {
        current: Option<PathBuf>,
        certificate: bool,
    },
    Folder,
    PowerShellFolder,
    LocalProfileExecutable,
    LocalProfileFolder,
    SftpStartFolder(SftpStartFolder),
    DownloadFolder,
    GroupTriageParent(PathBuf),
    DeploymentEvidenceFolder,
    DeploymentSettingsParent,
    Save(String),
    SaveDockerFile(String),
    DockerUsageSnapshot,
    DockerUsageRecording,
    DockerUsageRecordingCheck,
    DockerUsageRecordingComparison,
    DockerUsageRecordingArchive,
    DockerUsageRecordingRegression,
    DockerUsageArchive,
    DockerUsageComparisonMarkdown,
    SaveWindowsZip(String),
    SaveSearchResults,
    Scrollback,
    MatchingLines(String),
    FindValues(String),
    CaptureTable(String),
    ScrollbackBookmarks,
    BookmarkRange,
    PaneText,
    PaneSelection,
    PaneReference,
    PaneImage,
    CommandOutput {
        suggestion: String,
        offer_markdown: bool,
    },
    CommandOutputDiff(String),
    CommandOutputArchive,
    ScratchpadResults,
    ScratchpadDifferences,
    ScratchpadExcerpt,
    OpenTerminalOutputs,
    OpenTerminalDifferences,
    DiagnosticTextDifferences,
    OpenTerminalOutput,
    OpenTerminalExcerpt,
    OpenTerminalExcerpts,
    WindowCommandHistory,
    GroupReport(String),
    SshLoginReport(String),
    SshLogSnapshot,
    SshBookmarkedLogSnapshot(NonZeroUsize),
    SshLogMatches,
    SshFilteredLog,
    SshLogMatchContext,
    SshLogBookmarkExcerpts,
    SshLogBookmarkFile {
        save: bool,
    },
    SshLogComparison,
    SshLogComparisonArchive,
    SshLogTimeline,
    SshLogTimelineMarkdown,
    ReplyMarkdown {
        incomplete: bool,
    },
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
    SaveSshGroupHealthPolicy,
    SshProcessHandles(String),
    SshProcessMemory(String),
    SshProcessMemoryHistory(String),
    SshProcessMemoryHistoryComparison,
    SshProcessMemoryHistoryComparisonMarkdown,
    SshProcessMemoryHistoryBudget,
    SshProcessMemoryComparison,
    SshProcessStorageHistory(String),
    SshProcessStorageComparison,
    SshProcessStorageBudget,
    SshDiskTimingBudget,
    SshMemoryActivityBudget,
    SshHealthHistory,
    SshHealthComparison,
    SshHealthIntervalComparison,
    SshHealthOomBudget,
    SshHealthComparisonArchive,
    SshHealthHistoryComparisonArchive,
    SshHealthHistoryComparisonMarkdown,
    OpenHealthBaseline,
    OpenSshGroupHealth,
    OpenGroupFileBaseline,
    RestoreSshGroupHealthRollout,
    OpenSshGroupHealthPolicy,
    OpenWatchJournalSource,
    OpenHealthHistoryBaseline,
    OpenProcessMemoryBaseline,
    OpenProcessStorageBaseline,
    GroupJsonReport(String),
    GroupRunComparison(String),
    GroupFileComparison,
    FolderComparison,
    SftpTransferHistory,
    GroupOutputExcerpt(String),
    GroupOutputDiff(String),
    GroupLiveRecording(String),
    SshHostList,
    SshGroupDefinition,
    StartRecording,
    OpenRecording,
    OpenDiagnostic {
        path: PathBuf,
        stage: DiagnosticStage,
    },
    OpenLogTimelineSources(PathBuf),
    RelinkLogTimelineSource(PathBuf),
    LocateSavedLogBookmark {
        path: PathBuf,
        archived: bool,
    },
    RestoreLogTimelineBundle(PathBuf),
    OpenTriageReport(PathBuf),
    CompareTriageReport(PathBuf),
    CompareTriageBatch(PathBuf),
    CheckTriageBudget(Option<PathBuf>),
    SaveTriageBudget(Option<PathBuf>),
    SaveTriageBudgetSettings(Option<PathBuf>),
    SaveTriageBatchBudget(PathBuf),
    SaveTriageReport(PathBuf),
    SaveCpuProfile(PathBuf),
    VerifyRawPerfData(PathBuf),
    OpenPacketCapture(PathBuf),
    ComparePacketCapture(PathBuf),
    SavePacketCapture(PathBuf),
    CaptureReport {
        capture: PathBuf,
        kind: CaptureReportKind,
        save: bool,
    },
    CaptureSettings {
        current: PathBuf,
        kind: CaptureFileKind,
        save: bool,
    },
    SavePacketExcerpt(PathBuf, &'static str),
    SavePacketExcerptZip(PathBuf),
    PacketExcerptFolder {
        path: PathBuf,
        mode: PacketExcerptFolderMode,
    },
    WiresharkExecutable(PathBuf),
    OpenSyscallTrace(PathBuf),
    SaveSyscallTrace(PathBuf),
    SyscallComparison,
    OpenSyscallComparisonSettings(PathBuf),
    SyscallSummaryComparison,
    CpuComparison,
    TriageComparison,
    TriageComparisonBundle,
    PacketComparison,
    FlameGraph {
        path: PathBuf,
        export: bool,
    },
}

pub(super) enum RolloutReceiptKind {
    Dotfiles,
    Tools,
}

pub(super) enum CaptureFileKind {
    Packet,
    Syscall,
    Cpu,
}

pub(super) enum CaptureReportKind {
    Packet,
    Syscall,
    CpuProfile,
}

#[derive(Clone, Copy)]
pub(super) enum DiagnosticStage {
    Open,
    Baseline,
    Candidate(Kind),
}

pub(super) enum PacketExcerptFolderMode {
    Open,
    Export,
    Import,
}

fn is_local_folder(folder: &Path) -> bool {
    use std::path::{Component, Prefix};
    if !folder.is_absolute() {
        return false;
    }
    let Some(Component::Prefix(prefix)) = folder.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let drive = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    // A typed UNC path or disconnected mapped drive is not a starting folder.
    (unsafe { matches!(GetDriveTypeW(PCWSTR(drive.as_ptr())), 2 | 3) }) && folder.is_dir()
}

fn local_folder(dialog: &IFileDialog, folder: &Path) -> bool {
    if !is_local_folder(folder) {
        return false;
    }
    unsafe {
        let wide: Vec<_> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        // The proposed parent (such as ~/.ssh) may not exist yet. In that case
        // leave the file dialog's normal starting directory available.
        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
            .and_then(|item| dialog.SetFolder(&item))
            .is_ok()
    }
}

pub(super) struct Selection {
    pub path: PathBuf,
    pub shortcut: WindowOptions,
    pub overwrite: bool,
    pub comparison_format: Option<ComparisonFormat>,
    pub command_markdown: bool,
    pub include_log_bookmarks: bool,
    pub log_bookmark_name: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum ComparisonFormat {
    Text,
    Json,
}

fn shell_path(item: &IShellItem) -> wincore::Result<PathBuf> {
    unsafe {
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = OsString::from_wide(wide.as_wide());
        CoTaskMemFree(Some(wide.0.cast()));
        Ok(path.into())
    }
}

#[cfg(feature = "ui-smoke")]
fn fixture_picker_folder(dialog: &IFileDialog, variable: &str) -> wincore::Result<bool> {
    use std::os::windows::ffi::OsStrExt;
    let Some(folder) = std::env::var_os(variable) else {
        return Ok(false);
    };
    let path: Vec<_> = folder.encode_wide().chain(Some(0)).collect();
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        dialog.SetFolder(&item)?;
    }
    Ok(true)
}

// FOS_OVERWRITEPROMPT lets the shell ask for confirmation. Remember the destination it
// asked about so a new file appearing after Save can't turn into an implicit overwrite.
// The callback and its Rc state belong to the file picker's STA.
#[implement(IFileDialogEvents, Agile = false)]
struct SaveEvents {
    path: Option<Rc<RefCell<Option<PathBuf>>>>,
    suggestion: Option<Suggestion>,
    bookmark_name: Option<Rc<RefCell<Option<String>>>>,
}

impl IFileDialogEvents_Impl for SaveEvents_Impl {
    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        item: Ref<IShellItem>,
    ) -> wincore::Result<FDE_OVERWRITE_RESPONSE> {
        if let Some(path) = &self.path {
            *path.borrow_mut() = Some(shell_path(item.ok()?)?);
        }
        Ok(FDEOR_DEFAULT)
    }
    fn OnFileOk(&self, dialog: Ref<IFileDialog>) -> wincore::Result<()> {
        if let Some(bookmark_name) = &self.bookmark_name {
            let controls = dialog.ok()?.cast::<IFileDialogCustomize>()?;
            // A custom edit box belongs to the visible dialog, so read it before dismissal.
            unsafe {
                let wide = controls.GetEditBoxText(LOG_BOOKMARK_NAME)?;
                let name = PCWSTR(wide).to_string();
                CoTaskMemFree(Some(wide.cast()));
                *bookmark_name.borrow_mut() = Some(name?.trim().to_owned());
            }
        }
        Ok(())
    }
    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> wincore::Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> wincore::Result<()> {
        if let (Some(name), Ok(dialog)) = (&self.suggestion, dialog.ok()) {
            // Virtual folders and a dialog still initializing may have no filesystem path.
            // A failed suggestion must never prevent navigation.
            let _ = name.folder_changed(dialog);
        }
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> wincore::Result<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> wincore::Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> wincore::Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
}

pub(super) fn pick(owner: usize, purpose: Purpose) -> Result<Option<Selection>> {
    let mut selected = pick_items(owner, purpose, None)?;
    anyhow::ensure!(selected.len() <= 1, "Expected a single selection");
    Ok(selected.pop())
}

pub(super) fn pick_paths(owner: usize, purpose: Purpose) -> Result<Vec<PathBuf>> {
    pick_paths_from_folder(owner, purpose, None)
}

pub(super) fn pick_paths_from_folder(
    owner: usize,
    purpose: Purpose,
    initial_folder: Option<PathBuf>,
) -> Result<Vec<PathBuf>> {
    Ok(pick_items(owner, purpose, initial_folder)?
        .into_iter()
        .map(|item| item.path)
        .collect())
}

fn pick_items(
    owner: usize,
    purpose: Purpose,
    initial_folder: Option<PathBuf>,
) -> Result<Vec<Selection>> {
    // The modal dialog needs its own STA independently of the Reactor UI and worker threads.
    std::thread::Builder::new()
        .name("w11term file picker".into())
        .spawn(move || show(owner, purpose, initial_folder))
        .context("Starting file picker")?
        .join()
        .map_err(|_| anyhow!("File picker stopped"))?
}

fn show(owner: usize, purpose: Purpose, initial_folder: Option<PathBuf>) -> Result<Vec<Selection>> {
    let trace_label = if cfg!(feature = "ui-smoke") {
        match &purpose {
            Purpose::SshLogMatches
                if std::env::var_os("W11TERM_SFTP_LOG_PICKER_TRACE")
                    .is_some_and(|flag| flag == "1") =>
            {
                Some("SFTP log match")
            }
            Purpose::DotfilesBundle(_)
                if std::env::var_os("W11TERM_DOTFILES_PICKER_TRACE")
                    .is_some_and(|flag| flag == "1") =>
            {
                Some("dotfiles bundle")
            }
            _ => None,
        }
    } else {
        None
    };
    let trace = |stage| {
        if let Some(label) = trace_label {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "w11term {label} picker: {stage}");
        }
    };
    trace("starting STA setup");
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _apartment = Apartment;
        let clsid = if matches!(
            purpose,
            Purpose::UploadFiles
                | Purpose::UploadFolder
                | Purpose::CompareLocalFile
                | Purpose::CompareLocalFolder
                | Purpose::RecoverEditorCopy(_)
                | Purpose::ImportEditorCopy
                | Purpose::FileComparisonArchive { save: false }
                | Purpose::FolderReferenceArchive { save: false }
                | Purpose::OpenFolderComparisonReport
                | Purpose::OpenDeploymentEvidence
                | Purpose::OpenDeploymentComparison { .. }
                | Purpose::DeploymentComparisonBundle { save: false }
                | Purpose::OpenFolderCheckPolicy
                | Purpose::DeploymentSettings { save: false }
                | Purpose::DeploymentSettingsPackage { save: false }
                | Purpose::SshLogBookmarkFile { save: false }
                | Purpose::OpenRecording
                | Purpose::OpenDiagnostic { .. }
                | Purpose::OpenLogTimelineSources(_)
                | Purpose::RelinkLogTimelineSource(_)
                | Purpose::LocateSavedLogBookmark { .. }
                | Purpose::RestoreLogTimelineBundle(_)
                | Purpose::OpenHealthBaseline
                | Purpose::OpenSshGroupHealth
                | Purpose::OpenGroupFileBaseline
                | Purpose::RestoreSshGroupHealthRollout
                | Purpose::OpenSshGroupHealthPolicy
                | Purpose::OpenWatchJournalSource
                | Purpose::OpenHealthHistoryBaseline
                | Purpose::OpenProcessMemoryBaseline
                | Purpose::OpenProcessStorageBaseline
                | Purpose::OpenTriageReport(_)
                | Purpose::VerifyRawPerfData(_)
                | Purpose::CompareTriageReport(_)
                | Purpose::CompareTriageBatch(_)
                | Purpose::CheckTriageBudget(_)
                | Purpose::OpenPacketCapture(_)
                | Purpose::PacketExcerptFolder { .. }
                | Purpose::CaptureReport { save: false, .. }
                | Purpose::CaptureSettings { save: false, .. }
                | Purpose::ComparePacketCapture(_)
                | Purpose::WiresharkExecutable(_)
                | Purpose::OpenSyscallTrace(_)
                | Purpose::OpenSyscallComparisonSettings(_)
                | Purpose::FlameGraph { export: false, .. }
                | Purpose::SshConfig(_)
                | Purpose::DotfilesBundle(_)
                | Purpose::RolloutReceipt { save: false, .. }
                | Purpose::DotfileFragment(_)
                | Purpose::PrivatePageMarkdown
                | Purpose::DiagnosticText
                | Purpose::KeyboardShortcuts { save: false }
                | Purpose::WorkspaceFile { save: false }
                | Purpose::ToolBundle(_)
                | Purpose::ToolExecutable(_)
                | Purpose::OpenSshHostList
                | Purpose::OpenSshGroupDefinition
                | Purpose::SshIdentity { .. }
                | Purpose::Folder
                | Purpose::PowerShellFolder
                | Purpose::LocalProfileExecutable
                | Purpose::LocalProfileFolder
                | Purpose::SftpStartFolder(_)
                | Purpose::DownloadFolder
                | Purpose::GroupTriageParent(_)
                | Purpose::DeploymentEvidenceFolder
                | Purpose::DeploymentSettingsParent
        ) {
            FileOpenDialog
        } else {
            FileSaveDialog
        };
        let dialog: IFileDialog = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)?;
        trace("COM dialog created");
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
        let confirmed = Rc::new(RefCell::new(None));
        let multiple = matches!(
            purpose,
            Purpose::UploadFiles
                | Purpose::OpenSyscallTrace(_)
                | Purpose::OpenLogTimelineSources(_)
                | Purpose::OpenDiagnostic {
                    stage: DiagnosticStage::Open
                        | DiagnosticStage::Baseline
                        | DiagnosticStage::Candidate(Kind::SyscallTrace),
                    ..
                }
        );
        let require_local_folder = matches!(
            purpose,
            Purpose::SftpStartFolder(_) | Purpose::PowerShellFolder
        );
        let choosing_group_triage_parent = matches!(purpose, Purpose::GroupTriageParent(_));
        let log_comparison = matches!(purpose, Purpose::SshLogComparison);
        let command_formats = matches!(
            purpose,
            Purpose::CommandOutput {
                offer_markdown: true,
                ..
            }
        );
        let log_timeline_bundle = matches!(purpose, Purpose::SshLogTimelineBundle);
        let bookmark_line = match &purpose {
            Purpose::SshBookmarkedLogSnapshot(line) => Some(*line),
            _ => None,
        };
        let bookmark_name = bookmark_line.map(|_| Rc::new(RefCell::new(None)));
        let comparison_formats = log_comparison
            || matches!(
                purpose,
                Purpose::SyscallComparison | Purpose::TriageComparison | Purpose::PacketComparison
            );
        #[cfg(feature = "ui-smoke")]
        let fixture_start_folder = match &purpose {
            Purpose::CompareTriageBatch(_) => Some("W11TERM_TRIAGE_BATCH_PICKER_SMOKE_DIR"),
            Purpose::CheckTriageBudget(_)
            | Purpose::SaveTriageBudget(_)
            | Purpose::SaveTriageBudgetSettings(_)
            | Purpose::SaveTriageBatchBudget(_) => {
                Some("W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR")
            }
            Purpose::GroupTriageParent(_) => Some("W11TERM_GROUP_TRIAGE_PICKER_SMOKE_DIR"),
            Purpose::RestoreLogTimelineBundle(_) => Some("W11TERM_TIMELINE_RESTORE_SMOKE_DIR"),
            Purpose::OpenDiagnostic { .. }
            | Purpose::OpenLogTimelineSources(_)
            | Purpose::RelinkLogTimelineSource(_)
            | Purpose::LocateSavedLogBookmark { .. }
            | Purpose::OpenHealthHistoryBaseline
            | Purpose::OpenProcessMemoryBaseline
            | Purpose::OpenProcessStorageBaseline => Some("W11TERM_HEALTH_PICKER_SMOKE_DIR"),
            _ => None,
        };
        let mut shortcut_choices = None;
        let mut generated: Option<OsString> = None;
        let mut companion = None;
        let overwrite_path = match purpose {
            Purpose::OpenSyscallComparisonSettings(trace_path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Load syscall comparison settings"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("JSON comparison report (*.json)"),
                    pszSpec: w!("*.json"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = trace_path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::SaveSyscallTrace(path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Save syscall trace"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Syscall trace"),
                    pszSpec: w!("*.strace"),
                }])?;
                dialog.SetDefaultExtension(w!("strace"))?;
                generated = Some("syscall-trace.strace".into());
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT | FOS_NOTESTFILECREATE;
                options &= !FOS_OVERWRITEPROMPT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::OpenSyscallTrace(ref path) | Purpose::OpenDiagnostic { ref path, .. } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (title, filter) = match purpose {
                    Purpose::OpenDiagnostic {
                        stage: DiagnosticStage::Open,
                        ..
                    } => (w!("Open saved diagnostic"), None),
                    Purpose::OpenDiagnostic {
                        stage: DiagnosticStage::Baseline,
                        ..
                    } => (w!("Choose baseline diagnostic"), None),
                    Purpose::OpenDiagnostic {
                        stage: DiagnosticStage::Candidate(kind),
                        ..
                    } => match kind {
                        Kind::CpuProfile => (
                            w!("Choose after CPU profile"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Folded stacks"),
                                pszSpec: w!("*.folded;*.collapsed"),
                            }),
                        ),
                        Kind::TriageReport | Kind::TriageComparisonBundle => (
                            w!("Choose after triage report"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Linux triage reports"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::TriageBatch => (
                            w!("Choose after Linux triage batch"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Linux triage batch summaries"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::DeploymentEvidence => (
                            w!("Choose after deployment evidence ZIP"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Deployment evidence ZIPs"),
                                pszSpec: w!("*.zip"),
                            }),
                        ),
                        Kind::DeploymentComparisonBundle => (
                            w!("Open deployment comparison bundle"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Deployment comparison bundles"),
                                pszSpec: w!("*.w11deployment"),
                            }),
                        ),
                        Kind::DeploymentSettingsPackage => (
                            w!("Choose after deployment settings package"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Deployment settings packages"),
                                pszSpec: w!("*.w11rollout"),
                            }),
                        ),
                        Kind::DockerUsageSnapshot => (
                            w!("Choose after Docker usage snapshot"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Docker usage snapshots"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::DockerUsageArchive => (
                            w!("Choose Docker usage comparison archive"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Docker usage comparisons"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::DockerUsageRecording => (
                            w!("Choose after Docker usage recording"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Docker usage recordings"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::DockerUsageRecordingArchive => (
                            w!("Open Docker recording comparison archive"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Docker recording comparison archives"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthSnapshot | Kind::HealthComparison => (
                            w!("Choose after SSH Health snapshot"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH Health snapshots"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::GroupHealthReport => (
                            w!("Choose after SSH group Health report"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH group Health reports"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::GroupHealthRolloutSetup => (
                            w!("Open SSH group Health rollout setup"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH group Health rollout setups"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::GroupHealthCheck => (
                            w!("Choose after SSH group Health check report"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH group Health check reports"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::GroupHealthWatch => (
                            w!("Choose after SSH group Health watch"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH group Health watch evidence"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::GroupHealthWatchComparison => (
                            w!("Open SSH group Health watch comparison"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH group Health watch comparison archives"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthHistory | Kind::HealthHistoryComparison => (
                            w!("Choose after SSH Health history"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH Health histories"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthOomEvidence => (
                            w!("Choose after SSH OOM evidence bundle"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH OOM evidence bundles"),
                                pszSpec: w!("*.w11oom"),
                            }),
                        ),
                        Kind::HealthLog | Kind::HealthLogComparison | Kind::HealthLogTimeline => {
                            (w!("Choose after SSH log snapshot"), None)
                        }
                        Kind::HealthProcessHandles => (
                            w!("Choose after SSH process handles"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process handle reports"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessMemory => (
                            w!("Choose after SSH process memory report"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process memory reports"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessMemoryHistory => (
                            w!("Choose after SSH process memory history"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process memory histories"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessMemoryHistoryComparison => (
                            w!("Choose SSH process memory history comparison"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process memory history comparisons"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessMemoryComparison => (
                            w!("Choose SSH process memory comparison"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process memory comparisons"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessStorageHistory => (
                            w!("Choose after process storage I/O history"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("SSH process storage I/O histories"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::HealthProcessStorageComparison => (
                            w!("Choose process storage I/O comparison"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Process storage I/O comparisons"),
                                pszSpec: w!("*.json"),
                            }),
                        ),
                        Kind::SyscallTrace => (w!("Choose failing syscall trace"), None),
                        Kind::FileComparison => (
                            w!("Open file or pane comparison"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("File and pane comparisons"),
                                pszSpec: w!("*.w11diff"),
                            }),
                        ),
                        Kind::PacketCapture => (
                            w!("Choose after packet capture"),
                            Some(COMDLG_FILTERSPEC {
                                pszName: w!("Packet captures"),
                                pszSpec: w!("*.pcap;*.pcapng;*.cap"),
                            }),
                        ),
                    },
                    _ => (w!("Open syscall trace"), None),
                };
                dialog.SetTitle(title)?;
                if let Some(filter) = filter {
                    dialog.SetFileTypes(&[filter])?;
                }
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if multiple {
                    options |= FOS_ALLOWMULTISELECT;
                }
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::OpenLogTimelineSources(path) => {
                dialog.SetTitle(w!("Choose saved SSH log snapshots"))?;
                options |= FOS_FILEMUSTEXIST
                    | FOS_PATHMUSTEXIST
                    | FOS_DONTADDTORECENT
                    | FOS_ALLOWMULTISELECT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::GroupTriageParent(folder) => {
                dialog.SetTitle(w!("Choose a parent folder for Linux triage"))?;
                dialog.SetOkButtonLabel(w!("Choose folder"))?;
                options |= FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                local_folder(&dialog, &folder);
                None
            }
            Purpose::RestoreLogTimelineBundle(path) => {
                dialog.SetTitle(w!("Choose a folder for the SSH log timeline"))?;
                dialog.SetOkButtonLabel(w!("Restore here"))?;
                options |= FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::RelinkLogTimelineSource(ref path)
            | Purpose::LocateSavedLogBookmark { ref path, .. } => {
                dialog.SetTitle(match purpose {
                    Purpose::LocateSavedLogBookmark { archived: true, .. } => {
                        w!("Locate matching SSH log comparison")
                    }
                    Purpose::LocateSavedLogBookmark { .. } => {
                        w!("Locate matching SSH log snapshot")
                    }
                    _ => w!("Locate SSH log snapshot"),
                })?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::OpenHealthBaseline
            | Purpose::OpenSshGroupHealth
            | Purpose::OpenGroupFileBaseline
            | Purpose::RestoreSshGroupHealthRollout
            | Purpose::OpenSshGroupHealthPolicy
            | Purpose::OpenWatchJournalSource
            | Purpose::OpenHealthHistoryBaseline
            | Purpose::OpenProcessMemoryBaseline
            | Purpose::OpenProcessStorageBaseline => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (title, name) = match purpose {
                    Purpose::OpenGroupFileBaseline => (
                        w!("Choose a saved SSH group file report"),
                        w!("SSH group file reports"),
                    ),
                    Purpose::OpenSshGroupHealth => (
                        w!("Choose baseline SSH group Health report"),
                        w!("SSH group Health reports"),
                    ),
                    Purpose::RestoreSshGroupHealthRollout => (
                        w!("Restore SSH group Health rollout baseline"),
                        w!("SSH group Health reports and rollout setups"),
                    ),
                    Purpose::OpenSshGroupHealthPolicy => (
                        w!("Open SSH group Health policy"),
                        w!("SSH group Health policies"),
                    ),
                    Purpose::OpenWatchJournalSource => (
                        w!("Open source SSH Health watch"),
                        w!("Saved SSH Health watches and comparisons"),
                    ),
                    Purpose::OpenHealthHistoryBaseline => (
                        w!("Choose baseline SSH Health history"),
                        w!("SSH Health histories"),
                    ),
                    Purpose::OpenProcessMemoryBaseline => (
                        w!("Choose baseline SSH process memory history"),
                        w!("SSH process memory histories"),
                    ),
                    Purpose::OpenProcessStorageBaseline => (
                        w!("Choose baseline process storage I/O history"),
                        w!("Process storage I/O histories"),
                    ),
                    _ => (
                        w!("Choose baseline SSH Health snapshot"),
                        w!("SSH Health snapshots"),
                    ),
                };
                dialog.SetTitle(title)?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: name,
                    pszSpec: w!("*.json"),
                }])?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                None
            }
            Purpose::OpenPacketCapture(ref path) | Purpose::ComparePacketCapture(ref path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(if matches!(purpose, Purpose::ComparePacketCapture(_)) {
                    w!("Choose after packet capture")
                } else {
                    w!("Open packet capture")
                })?;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Packet captures"),
                        pszSpec: w!("*.pcap;*.pcapng;*.cap"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::CaptureSettings {
                current,
                kind,
                save,
            } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: match kind {
                        CaptureFileKind::Packet => w!("Packet capture settings"),
                        CaptureFileKind::Syscall => w!("Syscall capture settings"),
                        CaptureFileKind::Cpu => w!("CPU capture settings"),
                    },
                    pszSpec: w!("*.json"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                dialog.SetTitle(match (&kind, save) {
                    (CaptureFileKind::Packet, true) => w!("Save packet capture settings"),
                    (CaptureFileKind::Packet, false) => w!("Open packet capture settings"),
                    (CaptureFileKind::Syscall, true) => w!("Save syscall capture settings"),
                    (CaptureFileKind::Syscall, false) => w!("Open syscall capture settings"),
                    (CaptureFileKind::Cpu, true) => w!("Save CPU capture settings"),
                    (CaptureFileKind::Cpu, false) => w!("Open CPU capture settings"),
                })?;
                if save {
                    dialog.SetDefaultExtension(w!("json"))?;
                    generated = Some(
                        match kind {
                            CaptureFileKind::Packet => "packet-capture-settings.json",
                            CaptureFileKind::Syscall => "syscall-capture-settings.json",
                            CaptureFileKind::Cpu => "cpu-capture-settings.json",
                        }
                        .into(),
                    );
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::SavePacketCapture(path) | Purpose::WiresharkExecutable(path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if clsid == FileSaveDialog {
                    dialog.SetTitle(w!("Save packet capture"))?;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Packet capture"),
                        pszSpec: w!("*.pcap"),
                    }])?;
                    dialog.SetDefaultExtension(w!("pcap"))?;
                    generated = Some("packet-capture.pcap".into());
                    options |= FOS_NOTESTFILECREATE;
                    options &= !FOS_OVERWRITEPROMPT;
                } else {
                    dialog.SetTitle(w!("Choose Wireshark executable"))?;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Windows applications"),
                        pszSpec: w!("*.exe"),
                    }])?;
                    options |= FOS_FILEMUSTEXIST;
                }
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::CaptureReport {
                capture,
                kind,
                save,
            } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                dialog.SetTitle(match (&kind, save) {
                    (CaptureReportKind::Packet, true) => w!("Save packet capture report"),
                    (CaptureReportKind::Packet, false) => w!("Open packet capture report"),
                    (CaptureReportKind::Syscall, true) => w!("Save syscall capture report"),
                    (CaptureReportKind::Syscall, false) => w!("Open syscall capture report"),
                    (CaptureReportKind::CpuProfile, true) => w!("Save CPU profile report"),
                    (CaptureReportKind::CpuProfile, false) => w!("Open CPU profile report"),
                })?;
                if save {
                    dialog.SetDefaultExtension(w!("json"))?;
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: match kind {
                        CaptureReportKind::Packet => w!("Packet capture report"),
                        CaptureReportKind::Syscall => w!("Syscall capture report"),
                        CaptureReportKind::CpuProfile => w!("CPU profile report"),
                    },
                    pszSpec: w!("*.json"),
                }])?;
                let report = Suggestion::companion(&capture);
                if save {
                    companion = Some(report);
                } else {
                    report.set_initial(&dialog)?;
                }
                if let Some(folder) = capture.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::PacketExcerptFolder { path, mode } => {
                dialog.SetTitle(match mode {
                    PacketExcerptFolderMode::Open => w!("Open paired packet excerpts"),
                    PacketExcerptFolderMode::Export => {
                        w!("Choose a folder for paired packet excerpts")
                    }
                    PacketExcerptFolderMode::Import => {
                        w!("Choose a folder for imported packet excerpts")
                    }
                })?;
                options |= FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::SavePacketExcerptZip(folder) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Save packet excerpt ZIP"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("ZIP archive"),
                    pszSpec: w!("*.zip"),
                }])?;
                dialog.SetDefaultExtension(w!("zip"))?;
                let mut name = folder
                    .file_name()
                    .unwrap_or(std::ffi::OsStr::new("packet-excerpts"))
                    .to_os_string();
                name.push(".zip");
                generated = Some(name);
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                if let Some(parent) = folder.parent() {
                    local_folder(&dialog, parent);
                }
                None
            }
            Purpose::SavePacketExcerpt(path, extension) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (name, pattern, suffix, filename) = if extension == "pcapng" {
                    (
                        w!("PCAPNG capture"),
                        w!("*.pcapng"),
                        w!("pcapng"),
                        "capture-excerpt.pcapng",
                    )
                } else {
                    (
                        w!("PCAP capture"),
                        w!("*.pcap"),
                        w!("pcap"),
                        "capture-excerpt.pcap",
                    )
                };
                dialog.SetTitle(w!("Save capture excerpt"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: name,
                    pszSpec: pattern,
                }])?;
                dialog.SetDefaultExtension(suffix)?;
                generated = Some(filename.into());
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT | FOS_NOTESTFILECREATE;
                options &= !FOS_OVERWRITEPROMPT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::SaveCpuProfile(path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Save CPU profile"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Folded stacks"),
                    pszSpec: w!("*.folded"),
                }])?;
                dialog.SetDefaultExtension(w!("folded"))?;
                generated = Some("cpu-profile.folded".into());
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT | FOS_NOTESTFILECREATE;
                options &= !FOS_OVERWRITEPROMPT;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::VerifyRawPerfData(path) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                options |= FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST | FOS_DONTADDTORECENT;
                dialog.SetTitle(w!("Choose raw perf recording"))?;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Raw perf recordings"),
                        pszSpec: w!("*.data"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::FlameGraph { path, export } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if export {
                    dialog.SetTitle(w!("Export CPU flame graph"))?;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Scalable Vector Graphics"),
                        pszSpec: w!("*.svg"),
                    }])?;
                    dialog.SetDefaultExtension(w!("svg"))?;
                    generated = Some("cpu-flame-graph.svg".into());
                    options |= FOS_NOTESTFILECREATE;
                    options &= !FOS_OVERWRITEPROMPT;
                } else {
                    dialog.SetTitle(w!("Open folded stacks"))?;
                    dialog.SetFileTypes(&[
                        COMDLG_FILTERSPEC {
                            pszName: w!("Folded stacks"),
                            pszSpec: w!("*.folded;*.collapsed"),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: w!("All files"),
                            pszSpec: w!("*.*"),
                        },
                    ])?;
                    options |= FOS_FILEMUSTEXIST;
                }
                if let Some(folder) = path.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::OpenTriageReport(ref current)
            | Purpose::CompareTriageReport(ref current)
            | Purpose::SaveTriageReport(ref current) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Linux triage reports"),
                    pszSpec: w!("*.json"),
                }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if matches!(
                    &purpose,
                    Purpose::OpenTriageReport(_) | Purpose::CompareTriageReport(_)
                ) {
                    dialog.SetTitle(if matches!(&purpose, Purpose::CompareTriageReport(_)) {
                        w!("Choose after triage report")
                    } else {
                        w!("Open Linux triage report")
                    })?;
                    options |= FOS_FILEMUSTEXIST;
                } else {
                    dialog.SetTitle(w!("Save Linux triage report"))?;
                    generated = Some("linux-triage.json".into());
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                }
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::CompareTriageBatch(before) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Choose after Linux triage batch"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Linux triage batch summaries"),
                    pszSpec: w!("*.json"),
                }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = before.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::CheckTriageBudget(_)
            | Purpose::SaveTriageBudget(_)
            | Purpose::SaveTriageBudgetSettings(_)
            | Purpose::SaveTriageBatchBudget(_) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                let (description, current) = if let Purpose::CheckTriageBudget(current) = &purpose {
                    dialog.SetTitle(w!("Choose Linux triage budget settings"))?;
                    options |= FOS_FILEMUSTEXIST;
                    (w!("Linux triage budget settings"), current.as_deref())
                } else {
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                    match &purpose {
                        Purpose::SaveTriageBatchBudget(path) => {
                            dialog.SetTitle(w!("Save fleet budget verdict"))?;
                            generated = Some("fleet-budget-verdict.json".into());
                            (w!("Fleet budget verdicts"), Some(path.as_path()))
                        }
                        Purpose::SaveTriageBudget(path) => {
                            dialog.SetTitle(w!("Save triage budget verdict"))?;
                            generated = Some("triage-budget-verdict.json".into());
                            (w!("Triage budget verdicts"), path.as_deref())
                        }
                        Purpose::SaveTriageBudgetSettings(path) => {
                            dialog.SetTitle(w!("Save triage budget settings"))?;
                            generated = Some("triage-budgets.json".into());
                            (w!("Linux triage budget settings"), path.as_deref())
                        }
                        _ => unreachable!(),
                    }
                };
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: description,
                    pszSpec: w!("*.json"),
                }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                if let Some(folder) = current.and_then(|p| p.parent()) {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::StartRecording | Purpose::OpenRecording => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Terminal recordings"),
                        pszSpec: w!("*.vt"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
                dialog.SetDefaultExtension(w!("vt"))?;
                options |= FOS_PATHMUSTEXIST;
                if matches!(purpose, Purpose::StartRecording) {
                    dialog.SetTitle(w!("Start timed recording"))?;
                    generated = Some("session.vt".into());
                    // The recorder creates the capture and its sidecars exclusively.
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    dialog.SetTitle(w!("Open recording"))?;
                    options |= FOS_FILEMUSTEXIST;
                }
                #[cfg(feature = "ui-smoke")]
                if fixture_picker_folder(&dialog, "W11TERM_RECORDING_SMOKE_DIR")? {
                    options |= FOS_DONTADDTORECENT;
                }
                None
            }
            Purpose::UploadFiles => {
                dialog.SetTitle(w!("Choose files to upload"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_ALLOWMULTISELECT;
                #[cfg(feature = "ui-smoke")]
                if fixture_picker_folder(&dialog, "W11TERM_SFTP_PICKER_SMOKE_DIR")? {
                    options |= FOS_DONTADDTORECENT;
                }
                None
            }
            Purpose::CompareLocalFile => {
                dialog.SetTitle(w!("Choose a local file to compare"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_SFTP_PICKER_SMOKE_DIR")?;
                None
            }
            Purpose::RecoverEditorCopy(directory) => {
                dialog.SetTitle(w!("Recover VS Code working copy"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                local_folder(&dialog, &directory);
                None
            }
            Purpose::ImportEditorCopy => {
                dialog.SetTitle(w!("Import local version"))?;
                dialog.SetOkButtonLabel(w!("Import"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                None
            }
            Purpose::SshConfig(current) => {
                dialog.SetTitle(w!("Open OpenSSH config"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                // Leave file types unrestricted: OpenSSH usually names this file "config".
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::DotfilesBundle(ref current) | Purpose::ToolBundle(ref current) => {
                dialog.SetTitle(if matches!(&purpose, Purpose::ToolBundle(_)) {
                    w!("Choose SSH tool bundle")
                } else {
                    w!("Choose dotfiles bundle")
                })?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::DotfileFragment(current) => {
                dialog.SetTitle(w!("Choose a shell fragment file"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::KeyboardShortcuts { save } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(if save {
                    w!("Export keyboard shortcuts")
                } else {
                    w!("Import keyboard shortcuts")
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Keyboard shortcuts (*.json)"),
                    pszSpec: w!("*.json"),
                }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    options |= FOS_NOTESTFILECREATE;
                    options &= !FOS_OVERWRITEPROMPT;
                    generated = Some("w11term-shortcuts.json".into());
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            Purpose::WorkspaceFile { save } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(if save {
                    w!("Export workspace")
                } else {
                    w!("Import workspace")
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Workspace JSON"),
                    pszSpec: w!("*.json"),
                }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    generated = Some("workspace.json".into());
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            Purpose::WindowsShortcut(suggestion, window) => {
                shortcut_choices = shortcut::Choices::offer(&dialog, window)?;
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Save Windows shortcut"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Windows shortcut"),
                    pszSpec: w!("*.lnk"),
                }])?;
                dialog.SetDefaultExtension(w!("lnk"))?;
                let filename: Vec<_> = suggestion.encode_utf16().chain([0]).collect();
                dialog.SetFileName(PCWSTR(filename.as_ptr()))?;
                if let Ok(desktop) = SHGetKnownFolderItem::<IShellItem>(
                    &FOLDERID_Desktop,
                    KNOWN_FOLDER_FLAG(0),
                    None,
                ) {
                    let _ = dialog.SetDefaultFolder(&desktop);
                }
                options |= FOS_PATHMUSTEXIST
                    | FOS_DONTADDTORECENT
                    | FOS_NOTESTFILECREATE
                    | FOS_NODEREFERENCELINKS;
                options &= !FOS_OVERWRITEPROMPT;
                None
            }
            Purpose::DiagnosticText => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Open diagnostic text"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Diagnostic text"),
                        pszSpec: w!("*.txt;*.log;*.json;*.md;*.strace;*.csv;*.out"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
                None
            }
            Purpose::PrivatePageMarkdown => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Open private page Markdown"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Markdown files"),
                    pszSpec: w!("*.md;*.markdown"),
                }])?;
                None
            }
            Purpose::LocalProfileExecutable => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(w!("Choose a local executable"))?;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Windows applications"),
                        pszSpec: w!("*.exe;*.com"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                None
            }
            Purpose::ToolExecutable(current) => {
                dialog.SetTitle(w!("Choose a Linux executable"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::SaveDotfilesBundle {
                ref current,
                ref suggestion,
            }
            | Purpose::SaveToolBundle {
                ref current,
                ref suggestion,
            } => {
                dialog.SetTitle(if matches!(&purpose, Purpose::SaveDotfilesBundle { .. }) {
                    w!("Save new dotfiles bundle")
                } else {
                    w!("Save new SSH tool bundle")
                })?;
                let wide: Vec<_> = suggestion.encode_utf16().chain(Some(0)).collect();
                dialog.SetFileName(PCWSTR(wide.as_ptr()))?;
                dialog.SetDefaultExtension(w!("json"))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_NOTESTFILECREATE | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::RolloutReceipt {
                ref current,
                ref kind,
                save,
            } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                dialog.SetTitle(match (kind, save) {
                    (RolloutReceiptKind::Dotfiles, true) => w!("Save dotfile rollout receipt"),
                    (RolloutReceiptKind::Dotfiles, false) => w!("Open dotfile rollout receipt"),
                    (RolloutReceiptKind::Tools, true) => w!("Save SSH tool rollout receipt"),
                    (RolloutReceiptKind::Tools, false) => w!("Open SSH tool rollout receipt"),
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("JSON files"),
                    pszSpec: w!("*.json"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    generated = Some(
                        match kind {
                            RolloutReceiptKind::Dotfiles => "dotfile-rollout.json",
                            RolloutReceiptKind::Tools => "ssh-tool-rollout.json",
                        }
                        .into(),
                    );
                    dialog.SetDefaultExtension(w!("json"))?;
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                if let Some(folder) = current.parent() {
                    local_folder(&dialog, folder);
                }
                None
            }
            Purpose::OpenSshHostList => {
                dialog.SetTitle(w!("Open SSH host list"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_HOST_LIST_SMOKE_DIR")?;
                None
            }
            Purpose::OpenSshGroupDefinition => {
                dialog.SetTitle(w!("Open SSH group definition"))?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")?;
                None
            }
            Purpose::SshIdentity {
                current,
                certificate,
            } => {
                dialog.SetTitle(if certificate {
                    w!("Choose SSH user certificate")
                } else {
                    w!("Choose SSH private key")
                })?;
                options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                // OpenSSH private keys often have no extension.
                let seeded = current
                    .as_deref()
                    .and_then(Path::parent)
                    .is_some_and(|folder| local_folder(&dialog, folder));
                if !seeded && let Some(home) = std::env::home_dir() {
                    local_folder(&dialog, &home.join(".ssh"));
                }
                None
            }
            Purpose::Folder
            | Purpose::PowerShellFolder
            | Purpose::LocalProfileFolder
            | Purpose::SftpStartFolder(_)
            | Purpose::DownloadFolder
            | Purpose::DeploymentEvidenceFolder
            | Purpose::DeploymentSettingsParent
            | Purpose::UploadFolder
            | Purpose::CompareLocalFolder => {
                dialog.SetTitle(match purpose {
                    Purpose::PowerShellFolder => w!("Choose a folder for Windows PowerShell"),
                    Purpose::LocalProfileFolder => w!("Choose a starting directory"),
                    Purpose::SftpStartFolder(SftpStartFolder::Upload) => {
                        w!("Choose the default SFTP upload folder")
                    }
                    Purpose::SftpStartFolder(SftpStartFolder::Download) => {
                        w!("Choose the default SFTP download folder")
                    }
                    Purpose::DownloadFolder => w!("Choose a download destination folder"),
                    Purpose::DeploymentEvidenceFolder => {
                        w!("Choose a folder for deployment evidence")
                    }
                    Purpose::DeploymentSettingsParent => {
                        w!("Choose a parent folder for restored deployment settings")
                    }
                    Purpose::UploadFolder => w!("Choose a folder to upload"),
                    Purpose::CompareLocalFolder => w!("Choose a Windows folder for comparison"),
                    _ => w!("Choose a folder to share"),
                })?;
                options |= FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(
                    &dialog,
                    if matches!(purpose, Purpose::Folder) {
                        "W11TERM_FOLDER_SHARE_SMOKE_DIR"
                    } else {
                        "W11TERM_SFTP_PICKER_SMOKE_DIR"
                    },
                )?;
                None
            }
            Purpose::Save(suggestion) => {
                #[cfg(feature = "ui-smoke")]
                if fixture_picker_folder(&dialog, "W11TERM_SFTP_PICKER_SMOKE_DIR")? {
                    options |= FOS_DONTADDTORECENT;
                }
                let suggested: Vec<u16> = suggestion.encode_utf16().chain(Some(0)).collect();
                dialog.SetFileName(PCWSTR(suggested.as_ptr()))?;
                None
            }
            Purpose::SaveDockerFile(suggestion) => {
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")?;
                dialog.SetTitle(w!("Save container file"))?;
                let suggested: Vec<u16> = suggestion.encode_utf16().chain(Some(0)).collect();
                dialog.SetFileName(PCWSTR(suggested.as_ptr()))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            purpose @ (Purpose::SaveEditorCopy(_)
            | Purpose::SaveEditorComparison
            | Purpose::SavePaneComparison) => {
                if let Purpose::SaveEditorCopy(suggestion) = purpose {
                    dialog.SetTitle(w!("Save local editor copy"))?;
                    let suggested: Vec<u16> = suggestion.encode_utf16().chain(Some(0)).collect();
                    dialog.SetFileName(PCWSTR(suggested.as_ptr()))?;
                } else if matches!(purpose, Purpose::SavePaneComparison) {
                    dialog.SetTitle(w!("Save pane comparison as text"))?;
                    generated = Some("pane-comparison.txt".into());
                    dialog.SetDefaultExtension(w!("txt"))?;
                } else {
                    dialog.SetTitle(w!("Save file comparison as text"))?;
                    generated = Some("file-comparison.txt".into());
                    dialog.SetDefaultExtension(w!("txt"))?;
                }
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            purpose @ (Purpose::OpenDeploymentEvidence
            | Purpose::OpenDeploymentComparison { .. }
            | Purpose::SaveDeploymentEvidence) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let save = matches!(purpose, Purpose::SaveDeploymentEvidence);
                dialog.SetTitle(match purpose {
                    Purpose::SaveDeploymentEvidence => w!("Save deployment evidence ZIP"),
                    Purpose::OpenDeploymentComparison { after: false } => {
                        w!("Choose before deployment evidence ZIP")
                    }
                    Purpose::OpenDeploymentComparison { after: true } => {
                        w!("Choose after deployment evidence ZIP")
                    }
                    _ => w!("Open deployment evidence ZIP"),
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Deployment evidence ZIPs (*.zip)"),
                    pszSpec: w!("*.zip"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    dialog.SetDefaultExtension(w!("zip"))?;
                    generated = Some("deployment-evidence.zip".into());
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            purpose @ (Purpose::DeploymentComparisonBundle { save }
            | Purpose::DeploymentSettingsPackage { save }) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (title, label, filter, extension, suggestion) =
                    if matches!(purpose, Purpose::DeploymentSettingsPackage { .. }) {
                        (
                            if save {
                                w!("Save deployment settings package")
                            } else {
                                w!("Open deployment settings package")
                            },
                            w!("Deployment settings packages (*.w11rollout)"),
                            w!("*.w11rollout"),
                            w!("w11rollout"),
                            "deployment.w11rollout",
                        )
                    } else {
                        (
                            if save {
                                w!("Save deployment comparison bundle")
                            } else {
                                w!("Open deployment comparison bundle")
                            },
                            w!("Deployment comparison bundles (*.w11deployment)"),
                            w!("*.w11deployment"),
                            w!("w11deployment"),
                            "deployment-comparison.w11deployment",
                        )
                    };
                dialog.SetTitle(title)?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: label,
                    pszSpec: filter,
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    dialog.SetDefaultExtension(extension)?;
                    generated = Some(suggestion.into());
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            Purpose::SaveDeploymentSettingsComparison => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_SFTP_PICKER_SMOKE_DIR")?;
                dialog.SetTitle(w!("Save deployment settings comparison"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Markdown report (*.md)"),
                    pszSpec: w!("*.md"),
                }])?;
                dialog.SetDefaultExtension(w!("md"))?;
                generated = Some("deployment-settings-comparison.md".into());
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            purpose @ (Purpose::OpenFolderComparisonReport
            | Purpose::OpenFolderCheckPolicy
            | Purpose::SaveFolderCheckPolicy
            | Purpose::DeploymentSettings { .. }) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (title, filter, suggested) = match purpose {
                    Purpose::OpenFolderCheckPolicy => (
                        w!("Open folder check policy"),
                        w!("Folder check policies (*.json)"),
                        None,
                    ),
                    Purpose::SaveFolderCheckPolicy => (
                        w!("Save folder check policy"),
                        w!("Folder check policies (*.json)"),
                        Some("folder-policy.json"),
                    ),
                    Purpose::DeploymentSettings { save: false } => (
                        w!("Open deployment check settings"),
                        w!("Deployment check settings (*.json)"),
                        None,
                    ),
                    Purpose::DeploymentSettings { save: true } => (
                        w!("Save deployment check settings"),
                        w!("Deployment check settings (*.json)"),
                        Some("deployment-check-settings.json"),
                    ),
                    _ => (
                        w!("Open saved folder comparison"),
                        w!("Folder comparison reports (*.json)"),
                        None,
                    ),
                };
                dialog.SetTitle(title)?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: filter,
                    pszSpec: w!("*.json"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if let Some(suggested) = suggested {
                    generated = Some(suggested.into());
                    dialog.SetDefaultExtension(w!("json"))?;
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            purpose @ (Purpose::FileComparisonArchive { save }
            | Purpose::FolderReferenceArchive { save }) => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                let (name, pattern, extension, title, filename) =
                    if matches!(purpose, Purpose::FolderReferenceArchive { .. }) {
                        (
                            w!("Saved folder references"),
                            w!("*.w11folder"),
                            w!("w11folder"),
                            if save {
                                w!("Save folder reference")
                            } else {
                                w!("Open saved folder reference")
                            },
                            "folder-reference.w11folder",
                        )
                    } else {
                        (
                            w!("Saved file comparisons"),
                            w!("*.w11diff"),
                            w!("w11diff"),
                            if save {
                                w!("Save reopenable file comparison")
                            } else {
                                w!("Open saved file comparison")
                            },
                            "file-comparison.w11diff",
                        )
                    };
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: name,
                    pszSpec: pattern,
                }])?;
                dialog.SetDefaultExtension(extension)?;
                dialog.SetTitle(title)?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    generated = Some(filename.into());
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            Purpose::SaveWindowsZip(suggestion) => {
                dialog.SetTitle(w!("Save verified Windows ZIP"))?;
                let suggested: Vec<u16> = suggestion.encode_utf16().chain(Some(0)).collect();
                dialog.SetFileName(PCWSTR(suggested.as_ptr()))?;
                dialog.SetDefaultExtension(w!("zip"))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            Purpose::SaveSearchResults => {
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_SFTP_PICKER_SMOKE_DIR")?;
                dialog.SetTitle(w!("Download marked search results"))?;
                dialog.SetFileNameLabel(w!("New folder name:"))?;
                dialog.SetOkButtonLabel(w!("Download"))?;
                dialog.SetFileName(w!("Search results"))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            Purpose::GroupLiveRecording(suggestion) => {
                #[cfg(feature = "ui-smoke")]
                if fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")? {
                    options |= FOS_DONTADDTORECENT;
                }
                dialog.SetTitle(w!("Record SSH group output"))?;
                generated = Some(suggestion.into());
                dialog.SetDefaultExtension(w!("txt"))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE;
                None
            }
            Purpose::SshLogBookmarkFile { save } => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")?;
                dialog.SetTitle(if save {
                    w!("Export SSH log bookmarks")
                } else {
                    w!("Import SSH log bookmarks")
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("SSH log bookmarks (*.w11bookmarks)"),
                    pszSpec: w!("*.w11bookmarks"),
                }])?;
                options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                if save {
                    generated = Some("ssh-log-bookmarks.w11bookmarks".into());
                    dialog.SetDefaultExtension(w!("w11bookmarks"))?;
                    options &= !FOS_OVERWRITEPROMPT;
                    options |= FOS_NOTESTFILECREATE;
                } else {
                    options |= FOS_FILEMUSTEXIST;
                }
                None
            }
            Purpose::SshLogBookmarkExcerpts => {
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                #[cfg(feature = "ui-smoke")]
                fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")?;
                dialog.SetTitle(w!("Save SSH log bookmark excerpts"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Markdown report (*.md)"),
                    pszSpec: w!("*.md"),
                }])?;
                generated = Some("ssh-log-bookmarks.md".into());
                dialog.SetDefaultExtension(w!("md"))?;
                options &= !FOS_OVERWRITEPROMPT;
                options |= FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE | FOS_DONTADDTORECENT;
                None
            }
            Purpose::SavePrivatePageMarkdown(_)
            | Purpose::Scrollback
            | Purpose::MatchingLines(_)
            | Purpose::FindValues(_)
            | Purpose::CaptureTable(_)
            | Purpose::ScrollbackBookmarks
            | Purpose::BookmarkRange
            | Purpose::PaneText
            | Purpose::PaneSelection
            | Purpose::PaneReference
            | Purpose::PaneImage
            | Purpose::CommandOutput { .. }
            | Purpose::CommandOutputDiff(_)
            | Purpose::CommandOutputArchive
            | Purpose::ScratchpadResults
            | Purpose::ScratchpadDifferences
            | Purpose::ScratchpadExcerpt
            | Purpose::OpenTerminalOutputs
            | Purpose::OpenTerminalDifferences
            | Purpose::DiagnosticTextDifferences
            | Purpose::OpenTerminalOutput
            | Purpose::OpenTerminalExcerpt
            | Purpose::OpenTerminalExcerpts
            | Purpose::WindowCommandHistory
            | Purpose::GroupReport(_)
            | Purpose::SshLoginReport(_)
            | Purpose::SshLogSnapshot
            | Purpose::SshBookmarkedLogSnapshot(_)
            | Purpose::SshLogMatches
            | Purpose::SshFilteredLog
            | Purpose::SshLogMatchContext
            | Purpose::SshLogComparison
            | Purpose::SshLogComparisonArchive
            | Purpose::SshLogTimeline
            | Purpose::SshLogTimelineMarkdown
            | Purpose::ReplyMarkdown { .. }
            | Purpose::SshLogSourceComparisonMarkdown
            | Purpose::SshLogTimelineBundle
            | Purpose::SshOomEvidence
            | Purpose::DockerUsageSnapshot
            | Purpose::DockerUsageRecording
            | Purpose::DockerUsageRecordingCheck
            | Purpose::DockerUsageRecordingComparison
            | Purpose::DockerUsageRecordingArchive
            | Purpose::DockerUsageRecordingRegression
            | Purpose::DockerUsageArchive
            | Purpose::DockerUsageComparisonMarkdown
            | Purpose::SshHealthSnapshot
            | Purpose::SshGroupHealth
            | Purpose::SshGroupHealthRolloutSetup
            | Purpose::SshGroupHealthCheck
            | Purpose::SshGroupHealthWatch
            | Purpose::SshGroupHealthWatchPolicyCheck
            | Purpose::SshGroupHealthWatchComparisonArchive
            | Purpose::SshGroupHealthWatchComparisonMarkdown
            | Purpose::SshGroupHealthWatchShownHostsMarkdown
            | Purpose::SshGroupHealthWatchHostHistoryComparison
            | Purpose::SaveSshGroupHealthPolicy
            | Purpose::SshProcessHandles(_)
            | Purpose::SshProcessMemory(_)
            | Purpose::SshProcessMemoryHistory(_)
            | Purpose::SshProcessMemoryHistoryComparison
            | Purpose::SshProcessMemoryHistoryComparisonMarkdown
            | Purpose::SshProcessMemoryHistoryBudget
            | Purpose::SshProcessMemoryComparison
            | Purpose::SshProcessStorageHistory(_)
            | Purpose::SshProcessStorageComparison
            | Purpose::SshProcessStorageBudget
            | Purpose::SshDiskTimingBudget
            | Purpose::SshMemoryActivityBudget
            | Purpose::SshHealthHistory
            | Purpose::SshHealthComparison
            | Purpose::SshHealthIntervalComparison
            | Purpose::SshHealthOomBudget
            | Purpose::SshHealthComparisonArchive
            | Purpose::SshHealthHistoryComparisonArchive
            | Purpose::SshHealthHistoryComparisonMarkdown
            | Purpose::GroupJsonReport(_)
            | Purpose::GroupRunComparison(_)
            | Purpose::GroupFileComparison
            | Purpose::FolderComparison
            | Purpose::SyscallComparison
            | Purpose::SyscallSummaryComparison
            | Purpose::CpuComparison
            | Purpose::TriageComparison
            | Purpose::TriageComparisonBundle
            | Purpose::PacketComparison
            | Purpose::SftpTransferHistory
            | Purpose::GroupOutputExcerpt(_)
            | Purpose::GroupOutputDiff(_)
            | Purpose::SshGroupDefinition
            | Purpose::SshHostList => {
                #[cfg(feature = "ui-smoke")]
                if fixture_picker_folder(&dialog, "W11TERM_EXPORT_SMOKE_DIR")? {
                    options |= FOS_DONTADDTORECENT;
                }
                let (title, suggestion, extension) = match &purpose {
                    Purpose::SavePrivatePageMarkdown(suggestion) => (
                        w!("Export private page Markdown"),
                        suggestion.as_str(),
                        w!("md"),
                    ),
                    Purpose::PaneImage => (w!("Save pane image"), "terminal.png", w!("png")),
                    Purpose::PaneText => (w!("Save visible pane text"), "pane.txt", w!("txt")),
                    Purpose::MatchingLines(suggestion) => {
                        (w!("Save matching lines"), suggestion.as_str(), w!("txt"))
                    }
                    Purpose::FindValues(suggestion) => {
                        (w!("Save matching text"), suggestion.as_str(), w!("txt"))
                    }
                    Purpose::CaptureTable(suggestion) => {
                        (w!("Save capture table"), suggestion.as_str(), w!("tsv"))
                    }
                    Purpose::ScrollbackBookmarks => (
                        w!("Save scrollback bookmarks"),
                        "scrollback-bookmarks.md",
                        w!("md"),
                    ),
                    Purpose::BookmarkRange => {
                        (w!("Save bookmark range"), "scrollback-range.txt", w!("txt"))
                    }
                    Purpose::PaneSelection => {
                        (w!("Save selection as text"), "selection.txt", w!("txt"))
                    }
                    Purpose::PaneReference => {
                        (w!("Save pane text reference"), "reference.txt", w!("txt"))
                    }
                    Purpose::CommandOutput { suggestion, .. } => {
                        (w!("Save command output"), suggestion.as_str(), w!("txt"))
                    }
                    Purpose::ScratchpadResults => (
                        w!("Save selected scratchpad results"),
                        "scratchpad-results.txt",
                        w!("txt"),
                    ),
                    Purpose::ScratchpadExcerpt => (
                        w!("Save scratchpad excerpt"),
                        "scratchpad-excerpt.txt",
                        w!("txt"),
                    ),
                    Purpose::ScratchpadDifferences => (
                        w!("Save scratchpad differences"),
                        "scratchpad-differences.txt",
                        w!("txt"),
                    ),
                    Purpose::OpenTerminalOutputs => (
                        w!("Save selected Open Terminal outputs"),
                        "open-terminal-outputs.txt",
                        w!("txt"),
                    ),
                    Purpose::OpenTerminalDifferences => (
                        w!("Save Open Terminal differences"),
                        "open-terminal-differences.txt",
                        w!("txt"),
                    ),
                    Purpose::DiagnosticTextDifferences => (
                        w!("Save diagnostic text differences"),
                        "diagnostic-differences.txt",
                        w!("txt"),
                    ),
                    Purpose::OpenTerminalOutput => (
                        w!("Save Open Terminal output"),
                        "open-terminal-output.txt",
                        w!("txt"),
                    ),
                    Purpose::OpenTerminalExcerpt => (
                        w!("Save Open Terminal excerpt"),
                        "open-terminal-excerpt.txt",
                        w!("txt"),
                    ),
                    Purpose::OpenTerminalExcerpts => (
                        w!("Save kept Open Terminal excerpts"),
                        "open-terminal-excerpts.txt",
                        w!("txt"),
                    ),
                    Purpose::CommandOutputDiff(suggestion) => (
                        w!("Save command output differences"),
                        suggestion.as_str(),
                        w!("txt"),
                    ),
                    Purpose::CommandOutputArchive => (
                        w!("Save both command outputs"),
                        "command-output.w11diff",
                        w!("w11diff"),
                    ),
                    Purpose::WindowCommandHistory => (
                        w!("Save command history results as JSON"),
                        "w11term-command-history.json",
                        w!("json"),
                    ),
                    Purpose::GroupReport(suggestion) => (
                        w!("Save SSH group results as text"),
                        suggestion.as_str(),
                        w!("txt"),
                    ),
                    Purpose::SshLoginReport(suggestion) => {
                        (w!("Save SSH login report"), suggestion.as_str(), w!("txt"))
                    }
                    Purpose::SshLogSnapshot => (
                        w!("Save SSH log snapshot"),
                        "ssh-log-snapshot.txt",
                        w!("txt"),
                    ),
                    Purpose::SshBookmarkedLogSnapshot(_) => (
                        w!("Save SSH log snapshot and bookmark"),
                        "ssh-log-snapshot.txt",
                        w!("txt"),
                    ),
                    Purpose::SshLogMatches => {
                        (w!("Save SSH log matches"), "ssh-log-matches.txt", w!("txt"))
                    }
                    Purpose::SshFilteredLog => (
                        w!("Save filtered SSH log lines"),
                        "ssh-log-filtered.txt",
                        w!("txt"),
                    ),
                    Purpose::SshLogMatchContext => (
                        w!("Save SSH log matches with context"),
                        "ssh-log-context.txt",
                        w!("txt"),
                    ),
                    Purpose::SshLogComparison => (
                        w!("Export SSH log comparison"),
                        "ssh-log-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshLogTimelineBundle => (
                        w!("Save portable SSH log timeline"),
                        "ssh-log-timeline.w11timelinebundle",
                        w!("w11timelinebundle"),
                    ),
                    Purpose::SshOomEvidence => (
                        w!("Save OOM evidence bundle"),
                        "ssh-oom-evidence.w11oom",
                        w!("w11oom"),
                    ),
                    Purpose::SshLogTimeline => (
                        w!("Save SSH log timeline"),
                        "ssh-log-timeline.w11timeline",
                        w!("w11timeline"),
                    ),
                    Purpose::SshLogTimelineMarkdown => (
                        w!("Export SSH log timeline as Markdown"),
                        "ssh-log-timeline.md",
                        w!("md"),
                    ),
                    Purpose::ReplyMarkdown { incomplete: true } => (
                        w!("Save incomplete reply as Markdown"),
                        "analysis-reply-incomplete.md",
                        w!("md"),
                    ),
                    Purpose::ReplyMarkdown { incomplete: false } => {
                        (w!("Save reply as Markdown"), "analysis-reply.md", w!("md"))
                    }
                    Purpose::SshLogSourceComparisonMarkdown => (
                        w!("Export SSH log source comparison as Markdown"),
                        "ssh-log-source-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshLogComparisonArchive => (
                        w!("Save SSH log comparison"),
                        "ssh-log-comparison.w11log",
                        w!("w11log"),
                    ),
                    Purpose::TriageComparisonBundle => (
                        w!("Save Linux triage bundle"),
                        "linux-triage-comparison.w11triage",
                        w!("w11triage"),
                    ),
                    Purpose::DockerUsageSnapshot => (
                        w!("Save Docker usage snapshot"),
                        "docker-usage.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageRecording => (
                        w!("Save Docker usage recording"),
                        "docker-usage-recording.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageRecordingCheck => (
                        w!("Save Docker budget report"),
                        "docker-usage-budget.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageRecordingComparison => (
                        w!("Save Docker recording comparison"),
                        "docker-recording-comparison.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageRecordingArchive => (
                        w!("Save reopenable Docker recording comparison"),
                        "docker-recording-comparison-archive.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageRecordingRegression => (
                        w!("Save Docker regression verdict"),
                        "docker-recording-regression.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageArchive => (
                        w!("Save reopenable Docker usage comparison"),
                        "docker-usage-comparison.json",
                        w!("json"),
                    ),
                    Purpose::DockerUsageComparisonMarkdown => (
                        w!("Export Docker usage comparison as Markdown"),
                        "docker-usage-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshHealthSnapshot => (
                        w!("Save SSH Health snapshot"),
                        "ssh-health.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealth => (
                        w!("Save SSH group Health report"),
                        "ssh-group-health.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthRolloutSetup => (
                        w!("Save SSH group Health rollout setup"),
                        "ssh-group-health-rollout-setup.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthCheck => (
                        w!("Save SSH group Health check report"),
                        "ssh-group-health-check.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthWatch => (
                        w!("Save SSH group Health watch"),
                        "ssh-group-health-watch.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthWatchPolicyCheck => (
                        w!("Save SSH group Health watch recheck"),
                        "ssh-group-health-watch-recheck.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthWatchComparisonArchive => (
                        w!("Save SSH group Health watch comparison"),
                        "ssh-group-health-watch-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshGroupHealthWatchComparisonMarkdown => (
                        w!("Export SSH group Health watch comparison as Markdown"),
                        "ssh-group-health-watch-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshGroupHealthWatchShownHostsMarkdown => (
                        w!("Export shown SSH group Health watch hosts as Markdown"),
                        "ssh-group-health-watch-shown-hosts.md",
                        w!("md"),
                    ),
                    Purpose::SshGroupHealthWatchHostHistoryComparison => (
                        w!("Save SSH group Health watch host comparison"),
                        "ssh-group-health-watch-host-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SaveSshGroupHealthPolicy => (
                        w!("Save SSH group Health policy"),
                        "ssh-group-health-policy.json",
                        w!("json"),
                    ),
                    Purpose::SshProcessHandles(suggestion) => (
                        w!("Save SSH process handles"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::SshProcessMemory(suggestion) => (
                        w!("Save SSH process memory report"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::SshProcessMemoryHistory(suggestion) => (
                        w!("Save SSH process memory history"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::SshProcessMemoryHistoryComparison => (
                        w!("Save SSH process memory history comparison"),
                        "ssh-process-memory-history-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshProcessMemoryHistoryComparisonMarkdown => (
                        w!("Export SSH process memory history comparison as Markdown"),
                        "ssh-process-memory-history-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshProcessMemoryHistoryBudget => (
                        w!("Save SSH process memory budget report"),
                        "ssh-process-memory-history-budget.json",
                        w!("json"),
                    ),
                    Purpose::SshProcessMemoryComparison => (
                        w!("Save SSH process memory comparison"),
                        "ssh-process-memory-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshProcessStorageHistory(suggestion) => (
                        w!("Save process storage I/O history"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::SshProcessStorageComparison => (
                        w!("Save process storage I/O comparison"),
                        "process-storage-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshProcessStorageBudget => (
                        w!("Save process storage I/O budget report"),
                        "process-storage-budget-check.json",
                        w!("json"),
                    ),
                    Purpose::SshDiskTimingBudget => (
                        w!("Save disk timing budget report"),
                        "ssh-disk-timing-budget.json",
                        w!("json"),
                    ),
                    Purpose::SshMemoryActivityBudget => (
                        w!("Save memory activity budget report"),
                        "ssh-memory-activity-budget.json",
                        w!("json"),
                    ),
                    Purpose::SshHealthHistory => (
                        w!("Save SSH Health history"),
                        "ssh-health-history.json",
                        w!("json"),
                    ),
                    Purpose::SshHealthComparison => (
                        w!("Export SSH Health comparison as Markdown"),
                        "ssh-health-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshHealthIntervalComparison => (
                        w!("Export SSH Health interval comparison as Markdown"),
                        "ssh-health-interval-comparison.md",
                        w!("md"),
                    ),
                    Purpose::SshHealthOomBudget => (
                        w!("Save OOM budget report"),
                        "ssh-health-oom-budget.json",
                        w!("json"),
                    ),
                    Purpose::SshHealthComparisonArchive => (
                        w!("Save SSH Health comparison"),
                        "ssh-health-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshHealthHistoryComparisonArchive => (
                        w!("Save SSH Health history comparison"),
                        "ssh-health-history-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SshHealthHistoryComparisonMarkdown => (
                        w!("Export SSH Health history comparison as Markdown"),
                        "ssh-health-history-comparison.md",
                        w!("md"),
                    ),
                    Purpose::GroupJsonReport(suggestion) => (
                        w!("Save SSH group results as JSON"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::GroupFileComparison => (
                        w!("Save SSH group file comparison as JSON"),
                        "ssh-group-files.json",
                        w!("json"),
                    ),
                    Purpose::GroupRunComparison(suggestion) => (
                        w!("Save SSH group run comparison as JSON"),
                        suggestion.as_str(),
                        w!("json"),
                    ),
                    Purpose::FolderComparison => (
                        w!("Save folder comparison as JSON"),
                        "sftp-folder-comparison.json",
                        w!("json"),
                    ),
                    Purpose::SyscallComparison => (
                        w!("Save syscall comparison"),
                        "syscall-comparison.txt",
                        w!("txt"),
                    ),
                    Purpose::SyscallSummaryComparison => (
                        w!("Save syscall summary comparison"),
                        "syscall-summary-comparison.json",
                        w!("json"),
                    ),
                    Purpose::CpuComparison => (
                        w!("Save CPU profile comparison"),
                        "cpu-profile-comparison.json",
                        w!("json"),
                    ),
                    Purpose::TriageComparison => (
                        w!("Save Linux triage comparison"),
                        "linux-triage-comparison.txt",
                        w!("txt"),
                    ),
                    Purpose::PacketComparison => (
                        w!("Save packet capture comparison"),
                        "packet-capture-comparison.txt",
                        w!("txt"),
                    ),
                    Purpose::SftpTransferHistory => (
                        w!("Save recent SFTP transfers as JSON"),
                        "sftp-transfers.json",
                        w!("json"),
                    ),
                    Purpose::GroupOutputExcerpt(suggestion) => (
                        w!("Save shown SSH group output"),
                        suggestion.as_str(),
                        w!("txt"),
                    ),
                    Purpose::GroupOutputDiff(suggestion) => (
                        w!("Save SSH group differences"),
                        suggestion.as_str(),
                        w!("txt"),
                    ),
                    Purpose::SshHostList => (w!("Save SSH host list"), "ssh-hosts.txt", w!("txt")),
                    Purpose::SshGroupDefinition => (
                        w!("Save SSH group definition"),
                        "ssh-group.json",
                        w!("json"),
                    ),
                    _ => (w!("Save scrollback as text"), "terminal.txt", w!("txt")),
                };
                dialog.SetTitle(title)?;
                if matches!(
                    purpose,
                    Purpose::SavePrivatePageMarkdown(_)
                        | Purpose::ScrollbackBookmarks
                        | Purpose::DockerUsageComparisonMarkdown
                        | Purpose::SshHealthComparison
                        | Purpose::SshHealthIntervalComparison
                        | Purpose::SshHealthHistoryComparisonMarkdown
                        | Purpose::SshGroupHealthWatchComparisonMarkdown
                        | Purpose::SshGroupHealthWatchShownHostsMarkdown
                        | Purpose::SshProcessMemoryHistoryComparisonMarkdown
                        | Purpose::SshLogTimelineMarkdown
                        | Purpose::ReplyMarkdown { .. }
                        | Purpose::SshLogSourceComparisonMarkdown
                ) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Markdown (*.md)"),
                        pszSpec: w!("*.md"),
                    }])?;
                }
                if matches!(
                    purpose,
                    Purpose::SshLogTimeline | Purpose::SshLogTimelineBundle
                ) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    let filter = if matches!(purpose, Purpose::SshLogTimelineBundle) {
                        COMDLG_FILTERSPEC {
                            pszName: w!("Portable SSH log timeline (*.w11timelinebundle)"),
                            pszSpec: w!("*.w11timelinebundle"),
                        }
                    } else {
                        COMDLG_FILTERSPEC {
                            pszName: w!("SSH log timeline (*.w11timeline)"),
                            pszSpec: w!("*.w11timeline"),
                        }
                    };
                    dialog.SetFileTypes(&[filter])?;
                    options |= FOS_STRICTFILETYPES;
                }
                if matches!(purpose, Purpose::CommandOutputArchive) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Saved comparisons (*.w11diff)"),
                        pszSpec: w!("*.w11diff"),
                    }])?;
                    options |= FOS_STRICTFILETYPES | FOS_DONTADDTORECENT;
                }
                if matches!(purpose, Purpose::SshLogComparisonArchive) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("SSH log comparison (*.w11log)"),
                        pszSpec: w!("*.w11log"),
                    }])?;
                }
                if matches!(purpose, Purpose::SshOomEvidence) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("SSH OOM evidence (*.w11oom)"),
                        pszSpec: w!("*.w11oom"),
                    }])?;
                    options |= FOS_STRICTFILETYPES;
                }
                if matches!(purpose, Purpose::TriageComparisonBundle) {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("Linux triage comparison (*.w11triage)"),
                        pszSpec: w!("*.w11triage"),
                    }])?;
                }
                if command_formats {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    dialog.SetFileTypes(&[
                        COMDLG_FILTERSPEC {
                            pszName: w!("Output only (*.txt)"),
                            pszSpec: w!("*.txt"),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: w!("Command and output (*.md)"),
                            pszSpec: w!("*.md"),
                        },
                    ])?;
                    // Never inherit a previous choice to include command arguments.
                    dialog.SetFileTypeIndex(1)?;
                }
                if comparison_formats {
                    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                    let text = if log_comparison {
                        COMDLG_FILTERSPEC {
                            pszName: w!("Markdown report (*.md)"),
                            pszSpec: w!("*.md"),
                        }
                    } else {
                        COMDLG_FILTERSPEC {
                            pszName: w!("Text report (*.txt)"),
                            pszSpec: w!("*.txt"),
                        }
                    };
                    dialog.SetFileTypes(&[
                        text,
                        COMDLG_FILTERSPEC {
                            pszName: w!("JSON report (*.json)"),
                            pszSpec: w!("*.json"),
                        },
                    ])?;
                    dialog.SetFileTypeIndex(1)?;
                }
                if matches!(purpose, Purpose::SavePrivatePageMarkdown(_)) {
                    // The page name identifies a command when the Markdown is imported.
                    let wide: Vec<u16> = suggestion.encode_utf16().chain(Some(0)).collect();
                    dialog.SetFileName(PCWSTR(wide.as_ptr()))?;
                } else {
                    generated = Some(suggestion.into());
                }
                dialog.SetDefaultExtension(extension)?;
                // The atomic writer creates its own sibling file and reports any write errors.
                options |= FOS_NOTESTFILECREATE;
                if (comparison_formats && !log_comparison)
                    || matches!(
                        purpose,
                        Purpose::CpuComparison
                            | Purpose::SyscallSummaryComparison
                            | Purpose::TriageComparisonBundle
                            | Purpose::SshLogTimeline
                            | Purpose::SshLogTimelineMarkdown
                            | Purpose::ReplyMarkdown { .. }
                            | Purpose::SshLogSourceComparisonMarkdown
                            | Purpose::SshLogTimelineBundle
                            | Purpose::SshOomEvidence
                    )
                {
                    options |= FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
                    options &= !FOS_OVERWRITEPROMPT;
                    None
                } else {
                    options |= FOS_OVERWRITEPROMPT;
                    Some(confirmed.clone())
                }
            }
        };
        let bookmark_option = if log_timeline_bundle {
            let controls = dialog.cast::<IFileDialogCustomize>()?;
            controls.AddCheckButton(INCLUDE_LOG_BOOKMARKS, w!("Include saved bookmarks"), false)?;
            Some(controls)
        } else {
            None
        };
        if let Some(line) = bookmark_line {
            let controls = dialog.cast::<IFileDialogCustomize>()?;
            let suggestion: Vec<_> = format!("Line {line}").encode_utf16().chain([0]).collect();
            controls.StartVisualGroup(LOG_BOOKMARK_GROUP, w!("Bookmark name"))?;
            controls.AddEditBox(LOG_BOOKMARK_NAME, PCWSTR(suggestion.as_ptr()))?;
            controls.EndVisualGroup()?;
        }
        dialog.SetOptions(options)?;
        if let Some(folder) = initial_folder {
            local_folder(&dialog, &folder);
        }
        #[cfg(feature = "ui-smoke")]
        if let Some(variable) = fixture_start_folder {
            fixture_picker_folder(&dialog, variable)?;
        }
        let suggestion = companion.or_else(|| generated.map(Suggestion::now));
        if let Some(name) = &suggestion {
            name.set_initial(&dialog)?;
        }
        let cookie = if overwrite_path.is_some() || suggestion.is_some() {
            let sink: IFileDialogEvents = SaveEvents {
                path: overwrite_path,
                bookmark_name: bookmark_name.clone(),
                suggestion,
            }
            .into();
            Some(dialog.Advise(&sink)?)
        } else {
            None
        };
        trace("calling Show");
        let shown = dialog.Show(Some(HWND(owner as *mut _)));
        trace("Show returned");
        if let Some(cookie) = cookie {
            dialog.Unadvise(cookie)?;
        }
        match shown {
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                return Ok(Vec::new());
            }
            result => result?,
        }
        if multiple {
            let items = dialog.cast::<IFileOpenDialog>()?.GetResults()?;
            return (0..items.GetCount()?)
                .map(|index| {
                    Ok(Selection {
                        path: shell_path(&items.GetItemAt(index)?)?,
                        shortcut: WindowOptions::default(),
                        overwrite: false,
                        comparison_format: None,
                        command_markdown: false,
                        include_log_bookmarks: false,
                        log_bookmark_name: None,
                    })
                })
                .collect();
        }
        let path = shell_path(&dialog.GetResult()?)?;
        if require_local_folder {
            anyhow::ensure!(
                is_local_folder(&path),
                "Choose a folder on a local Windows drive"
            );
        }
        if choosing_group_triage_parent {
            anyhow::ensure!(
                path.is_dir(),
                "Choose an existing parent folder for Linux triage"
            );
        }
        let overwrite = confirmed.borrow().as_ref() == Some(&path);
        let comparison_format = if comparison_formats {
            Some(match dialog.GetFileTypeIndex()? {
                1 => ComparisonFormat::Text,
                2 => ComparisonFormat::Json,
                index => anyhow::bail!("Unexpected comparison file type {index}"),
            })
        } else {
            None
        };
        let command_markdown = command_formats
            && match dialog.GetFileTypeIndex()? {
                1 => false,
                2 => true,
                index => anyhow::bail!("Unexpected command file type {index}"),
            };
        let include_log_bookmarks = match bookmark_option {
            Some(controls) => controls
                .GetCheckButtonState(INCLUDE_LOG_BOOKMARKS)?
                .as_bool(),
            None => false,
        };
        Ok(vec![Selection {
            path,
            shortcut: shortcut_choices
                .map(shortcut::Choices::selected)
                .transpose()?
                .unwrap_or_default(),
            overwrite,
            comparison_format,
            command_markdown,
            include_log_bookmarks,
            log_bookmark_name: bookmark_name.and_then(|name| name.take()),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{Foundation::E_NOINTERFACE, System::Com::IAgileObject};

    #[test]
    fn save_events_are_apartment_bound() {
        let events: IFileDialogEvents = SaveEvents {
            path: Some(Rc::new(RefCell::new(None))),
            suggestion: None,
            bookmark_name: None,
        }
        .into();
        assert_eq!(
            events
                .cast::<IAgileObject>()
                .err()
                .map(|error| error.code()),
            Some(E_NOINTERFACE)
        );
    }
}
