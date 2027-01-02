use super::*;
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeSet, VecDeque},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::Weak,
};
use tokio::sync::{oneshot, watch};
use w11term::control::SftpCancelState;
use w11term::events::{SavedDownload, SftpTransferDetails};
use w11term::folder_grants::Authority;
use w11term::hints::SourcePosition;
use w11term::profiles::{BookmarkPeer, SftpStartFolder};
pub use w11term::sftp::TransferId;
use w11term::sftp::{
    CopyDestination, DEFAULT_TIMEOUT, EntryKind, FilenameMatch, FolderInventory, Job, JobProgress,
    Operation, SearchProgress, TRANSFER_TIMEOUT, TransferBatchProgress, TransferCancel,
    TransferOperation, TransferOutcome, TransferPhase, TransferProgress, image_preview_name,
    normalize_sha256, validate_download_name,
};

pub(super) mod analysis;
use analysis::ReviewChoice;
mod ancestors;
mod bookmarks;
pub(super) mod comparison_archive;
mod comparison_export;
mod comparison_view;
mod destination;
mod downloads;
mod editor;
mod entry_menu;
pub(super) mod find;
mod folder_batch;
pub(super) mod folder_picker;
pub(super) mod folder_report;
mod history;
mod link_target;
mod listing;
pub(super) mod log_document;
pub(super) mod markdown;
mod options;
pub(super) mod pinned_copy;
mod preview;
mod properties;
pub(super) mod recent_copies;
mod rename_batch;
mod sort;
mod text_draft;
mod toolbar;
mod transfer_queue;
mod uploads;
mod vscode;

use folder_batch::{Kind as FolderBatchKind, Origin as FolderBatchOrigin};
use folder_picker::FolderSource;
pub(super) use folder_report::window::WindowFolderReference;
use history::{FolderHistory, HistoryDirection};
pub use preview::PreviewKind;
pub(super) use preview::{BytePin, WindowReference};

pub(super) struct PreviewReferences<'a> {
    pub text: Option<&'a Arc<WindowReference>>,
    pub bytes: Option<&'a BytePin>,
}
pub(super) use properties::timestamp as file_timestamp;
pub use sort::SortOrder;
use transfer_queue::TransferQueue;
use uploads::DropPreparation;
pub use uploads::DropTarget;
use w11term::sftp::DropSource;

const PAGE_SIZE: usize = 32;
const PANEL_PADDING: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct DrawerLayout {
    width: f64,
    actions_max_height: f64,
}

impl DrawerLayout {
    fn for_window(width: f64, height: f64) -> Self {
        // WindowSize is in DIPs and includes the tall title bar. Reserve up to
        // three file buttons beneath the actions, sharing space on tiny windows.
        let body = (height - 48.0 - 2.0 * PANEL_PADDING).max(0.0);
        Self {
            width: (width * 0.45).clamp(1.0, 360.0),
            actions_max_height: body - (body * 0.4).min(112.0),
        }
    }

    fn content_width(self) -> f64 {
        (self.width - 2.0 * PANEL_PADDING).max(1.0)
    }
}

fn request_generation(operation: &Operation, generation: u64) -> Option<u64> {
    // A drawer opened before the first login can request its initial listing.
    // Once connected, every path belongs to the SSH peer that supplied it.
    match (operation, generation) {
        (Operation::Realpath { .. } | Operation::Ls { .. }, 0) => None,
        _ => Some(generation),
    }
}

fn focus_file_input(
    input: &ElementRef<TextBox>,
    attempt: u8,
    next: FileAction,
    context: &ComponentContext<TerminalApp>,
) {
    let sender = context.sender();
    let retry = next.clone();
    let queued = input.request_focus_result(move |result| {
        if attempt < 4 && !result.unwrap_or(false) {
            sender.send(Message::Files(retry.clone()));
        }
    });
    if !queued && attempt < 4 {
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(20));
            Message::Files(next)
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentView {
    File,
    Log,
    Compare(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogStart {
    Page(Option<NonZeroUsize>),
    Follow,
}

impl LogStart {
    fn line(self) -> Option<NonZeroUsize> {
        match self {
            Self::Page(line) => line,
            Self::Follow => None,
        }
    }
}

impl DocumentView {
    fn reference(
        self,
        reference: Option<&Arc<WindowReference>>,
    ) -> Result<Option<&Arc<WindowReference>>> {
        match self {
            Self::Compare(id) => reference
                .filter(|r| r.id == id)
                .map(Some)
                .context("The window reference changed. Reopen the comparison."),
            Self::File | Self::Log => Ok(None),
        }
    }

    pub(super) fn is_image(self, path: &str) -> bool {
        self == Self::File && image_preview_name(path)
    }

    fn parse_position(self, path: &str, text: &str) -> Result<Option<SourcePosition>> {
        if self.is_image(path) || matches!(self, Self::Compare(_)) {
            return Ok(None);
        }
        if self == Self::File {
            return document_position(text);
        }
        Ok(document_line_number(text)?.map(Into::into))
    }

    fn editable_position(self, mut position: SourcePosition) -> SourcePosition {
        if self != Self::File {
            position.column = None;
        }
        position
    }

    pub(super) fn preview(self, path: &str, position: Option<SourcePosition>) -> PreviewKind {
        match self {
            Self::File if self.is_image(path) => PreviewKind::Image,
            Self::File | Self::Compare(_) => PreviewKind::Text(position),
            Self::Log => PreviewKind::Log(LogStart::Page(position.map(|p| p.line))),
        }
    }
}

#[derive(Clone, Copy)]
pub enum PathFormat {
    Plain,
    Shell,
}

impl PathFormat {
    fn copy(self, path: &str) -> Result<()> {
        match self {
            Self::Plain => w11term::clipboard::write(path),
            Self::Shell => w11term::clipboard::write(&w11term::ssh::posix_shell_path(path)?),
        }
    }
}

#[derive(Clone)]
pub enum DraftPaths {
    Folder,
    Selected(ListedEntry),
    Marked(u64),
    Search(find::ResultsVersion, find::SearchPaths),
}

#[derive(Clone)]
pub enum FileAction {
    Toggle,
    OpenHere,
    ShowTransfer(u64),
    ShowSavedDownload(u64, SavedDownload),
    Bookmarks(u64, u64, bookmarks::Action),
    OpenSftpFolder(u64, u64, FolderSource, String, PickerOpen),
    OpenFilePath(u64, u64, DocumentView),
    UploadCopiedHere(u64, u64, String),
    CompareFolderPath(u64, u64, u64),
    OpenSavedSftpCopies(u64, u64),
    RunSavedSftpSearch(u64, u64, find::saved::Choice),
    ResetDefaultFolder(u64, u64, SftpStartFolder),
    OpenDefaultFolder(u64, u64, SftpStartFolder),
    Search(u64, u64, find::Action),
    FocusSearch(u64, u64, u64, u8),
    Follow(u64, u64, bool),
    Reveal(u64, u64, String, Option<String>),
    RevealPreview(u64, u64, String, String, PreviewKind),
    Close(u64),
    CancelTransfer(TransferId),
    Browse(u64, u64, u64, FolderNavigation),
    History(u64, u64, u64, HistoryDirection),
    GoToFolder(u64, u64, u64),
    ShowFolderReport(u64, u64, u64, folder_report::Kind),
    FolderReport(u64, u64, u64, folder_report::Action),
    LocalFolderCaptured(u64, u64, u64, Result<Arc<FolderInventory>, String>),
    ComparedEntryListed(
        u64,
        u64,
        u64,
        u64,
        Result<folder_report::ComparedListing, String>,
    ),
    ClearFolderReference(u64, u64, u64),
    CheckDeployment(u64, u64, u64),
    FolderReferenceArchive(u64, u64, folder_report::archive::Action),
    WindowFolderReference(u64, u64, folder_report::window::Action),
    PinnedCopy(u64, u64, pinned_copy::Action),
    OpenEntry(u64, u64, ListedEntry),
    EditFilter(u64, u64, u64, bool),
    FocusFilter(u64, u64, u64, u8),
    Filter(u64, u64, u64, FilenameFilterEdit),
    ClearFilter(u64, u64, u64),
    Sort(u64, u64, u64, SortOrder),
    Choose(u64, u64, ListedEntry),
    SelectDownloads(u64, u64, u64, bool),
    MarkDownload(u64, u64, ListedEntry, bool),
    BulkListingMarks(u64, u64, u64, u64, SelectionChange),
    CopyPath(u64, u64, u64, Option<ListedEntry>, PathFormat),
    CopyMarkedArguments(u64, u64, u64, u64),
    AppendPaths(u64, u64, u64, DraftPaths),
    Preview(u64, u64, FileTarget, PreviewKind),
    RefreshTail(u64, u64, u64),
    BytePreview(u64, u64, u64, preview::ByteAction),
    BytePinEdit(u64, u64, u64, Weak<()>, preview::BytePinEdit),
    SetTailFollow(u64, u64, u64, bool),
    SetTailLocalTimestamps(u64, u64, u64, bool),
    PollTail(u64, u64, u64),
    Log(u64, u64, u64, log_document::Action),
    Markdown(u64, u64, u64, markdown::Action),
    ClosePreview(u64, u64, u64),
    SavePreviewSnapshot(u64, u64, u64),
    PreviewSnapshotSaved(u64, u64, u64, Result<PathBuf, String>),
    OpenLinkTarget(u64, u64, u64),
    LinkTargetListed(u64, u64, u64, Result<link_target::Listing, String>),
    ShowFullPreview(u64, u64, u64, bool),
    MovePreviewMatch(u64, u64, u64, bool),
    FindInPreview(u64, u64, u64, String),
    CopySourceLocation(u64, u64, u64, SourcePosition),
    PinSourceLocation(
        u64,
        u64,
        u64,
        SourcePosition,
        Option<w11term::profiles::SftpFilePin>,
    ),
    CopyChecksum(u64, u64, u64),
    VerifyChecksum(u64, u64, u64),
    ComparisonReady(
        u64,
        u64,
        u64,
        u64,
        Result<preview::ComparisonOutput, String>,
    ),
    DismissComparison(u64, u64, u64, u64),
    DraftComparison(u64, u64, u64, u64),
    ComparisonSource(u64, u64, u64, Arc<()>),
    RefreshComparison(u64, u64, u64, preview::ComparisonRead),
    ReviewComparison(u64, u64, u64, u64, comparison_view::Action),
    PreviewComparisonExport(u64, u64, u64, preview::ExportAction),
    TextReference(u64, u64, preview::ReferenceAction),
    UseDotfilePreview(u64, u64, u64),
    ReviewPreview(u64, u64, u64, Arc<()>, ReviewChoice),
    Permissions(u64, u64, u64, preview::PermissionsAction),
    StartTextEditor(u64, u64, u64),
    RecentCopies(u64, u64, recent_copies::Action),
    ResumeTextEditor(u64, u64),
    TextEditor(u64, u64, editor::Action),
    EditorWorkReady(u64, u64, Arc<()>, Result<vscode::Update, String>),
    Rename(u64, u64, ListedEntry),
    RenameMarkedText(u64, u64, u64, rename_batch::Field, String),
    ConfirmRenameMarked(u64, u64, u64),
    MoveEntry(u64, u64, FileTarget),
    CopyEntry(u64, u64, FileTarget, CopyFileMode),
    StartFolderBatch(u64, u64, u64, FolderBatchKind),
    StopFolderBatch(u64, u64, u64),
    MoveDestination(u64, u64, u64, destination::Action),
    VerifyDownload(u64, u64, ListedEntry),
    Delete(u64, u64, ListedEntry),
    NewFolder(u64, u64, String),
    NewTextFile(u64, u64, u64),
    EditName(u64, u64, u64, String),
    EditFileLine(u64, u64, u64, String),
    UseSourceLocation(u64, u64, u64, String),
    ResumeDownload(u64, u64, u64, bool),
    FinishEdit(u64, u64, u64, ContentDialogResult),
    Page(u64, u64, u64, usize),
    OptionsExpanded(u64, u64, bool),
    Replace(u64, u64, bool),
    PreserveMtime(u64, u64, bool),
    AtomicUploads(u64, u64, bool),
    PreserveUploadTimes(u64, u64, bool),
    Pick(u64, u64, u64, TransferPicker),
    Picked(u64, u64, u64, TransferPicker, Result<Vec<PathBuf>, String>),
    Drop(DropTarget, Vec<PathBuf>),
    UploadCopied(DropTarget),
    PreparedDrop(DropTarget, TransferId, Result<Vec<DropSource>, String>),
    #[cfg(feature = "ui-smoke")]
    SmokeDrop(DropTarget, PathBuf),
    Listed(
        u64,
        u64,
        String,
        Option<HistoryDirection>,
        Result<Vec<Entry>, String>,
    ),
    Tick(u64),
}

#[derive(Clone, Copy)]
pub enum SelectionChange {
    MarkAll,
    Clear,
}

#[derive(Clone)]
pub enum FilenameFilterEdit {
    Query(String),
    Fuzzy(bool),
    ToggleHelp,
}

pub(super) enum CommandVisit {
    History(Arc<()>),
    Search(Arc<pane_picker::DirectoryVisit>),
    Running(Arc<pane_picker::RunningVisit>),
}

#[derive(Default)]
pub(super) struct FileDrawer {
    pub(super) open: bool,
    generation: u64,
    directory: Option<String>,
    history: FolderHistory,
    command_visit: Option<CommandVisit>,
    bookmarks: Option<bookmarks::List>,
    search: Option<find::Panel>,
    search_focus: Option<u64>,
    saved_search: Option<find::Panel>,
    /// Describes an explicit navigation request if either REALPATH or listing fails.
    opening_target: Option<String>,
    following: bool,
    last_report: Option<Arc<str>>,
    entries: Vec<Entry>,
    sort_order: SortOrder,
    filter: String,
    filter_fuzzy: bool,
    filter_show_help: bool,
    filter_revision: u64,
    filter_input: Option<ElementRef<TextBox>>,
    /// Indices into the sorted listing, used only when the query is nonempty.
    matches: Vec<usize>,
    listing_revision: u64,
    page: usize,
    selected: Option<String>,
    marked_downloads: Option<BTreeSet<String>>,
    marks_revision: u64,
    move_listing_refresh: Option<folder_batch::ListingRefresh>,
    reveal: Option<RevealTarget>,
    dialog: Option<EntryDialog>,
    copy_review: Option<pinned_copy::Review>,
    preview: Option<preview::EntryPreview>,
    text_reference: Option<preview::TextReference>,
    folder_report: Option<folder_report::Panel>,
    analysis_return: Option<analysis::Snapshot>,
    folder_reference: Option<Arc<FolderInventory>>,
    editor: Option<editor::Editor>,
    recent_copies: Option<recent_copies::Panel>,
    dialog_serial: u64,
    options_expanded: bool,
    replace: bool,
    preserve_mtime: bool,
    atomic_uploads: bool,
    preserve_upload_times: bool,
    picking: Option<u64>,
    parsing: bool,
    pending: Option<Pending>,
    queue: TransferQueue,
    last_download: Option<SavedDownload>,
    finished_transfer_details: Option<Arc<SftpTransferDetails>>,
    preparing_drop: Option<DropPreparation>,
    transfer_serial: u64,
    status: String,
    cached: RefCell<Option<CachedPanel>>,
}

struct CachedPanel {
    profile: Option<String>,
    shell_ready: bool,
    profile_ready: bool,
    layout: DrawerLayout,
    window_reference: Option<Weak<WindowReference>>,
    window_folder_reference: Option<Weak<WindowFolderReference>>,
    pinned_file: Option<Weak<pinned_copy::SourceFile>>,
    view: View,
}

#[derive(Clone, Copy)]
struct DrawerViewport<'a> {
    shell_ready: bool,
    profile_ready: bool,
    layout: DrawerLayout,
    window_reference: Option<&'a Arc<WindowReference>>,
    window_folder_reference: Option<&'a Arc<WindowFolderReference>>,
    pinned_file: Option<&'a Arc<pinned_copy::SourceFile>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    name: String,
    kind: ListedKind,
    mtime: Option<u32>,
    size: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ListedKind {
    Known(EntryKind),
    Missing,
    Unsupported,
}

impl ListedKind {
    fn from_attrs(attrs: &Value) -> Self {
        let mode = &attrs["permissions"];
        if mode.is_null() {
            return Self::Missing;
        }
        let permissions = mode.as_u64().and_then(|m| u32::try_from(m).ok());
        match EntryKind::from_permissions(permissions) {
            Some(kind) => Self::Known(kind),
            None if permissions.is_some_and(|mode| mode & 0o170000 == 0) => Self::Missing,
            None => Self::Unsupported,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ListedEntry {
    parent: String,
    revision: u64,
    name: String,
    kind: ListedKind,
}

#[derive(Clone, PartialEq, Eq)]
pub enum FileTarget {
    Listed(ListedEntry),
    Search(u64, FilenameMatch),
}

impl FileTarget {
    fn parent(&self) -> &str {
        match self {
            Self::Listed(entry) => &entry.parent,
            Self::Search(_, hit) => &hit.parent,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Listed(entry) => &entry.name,
            Self::Search(_, hit) => &hit.name,
        }
    }

    fn is_regular_file(&self) -> bool {
        match self {
            Self::Listed(entry) => entry.kind == ListedKind::Known(EntryKind::File),
            Self::Search(_, hit) => hit.kind == Some(EntryKind::File),
        }
    }

    fn into_location(self) -> (String, String) {
        match self {
            Self::Listed(entry) => (entry.parent, entry.name),
            Self::Search(_, hit) => (hit.parent, hit.name),
        }
    }
}

#[derive(Clone)]
pub enum TransferPicker {
    UploadFiles(String),
    UploadFolder(String),
    Download(FileTarget, Option<DownloadVerification>),
    DownloadMarked,
    DownloadSearch(u64),
    DefaultFolder(SftpStartFolder),
    ComparePreview(u64),
    LocalFolderReference(u64),
}

#[derive(Clone)]
pub struct DownloadVerification {
    sha256: String,
    resume: bool,
}

impl TransferPicker {
    fn start_folder(&self) -> Option<SftpStartFolder> {
        match self {
            Self::UploadFiles(_) | Self::UploadFolder(_) => Some(SftpStartFolder::Upload),
            Self::Download(..) | Self::DownloadMarked | Self::DownloadSearch(_) => {
                Some(SftpStartFolder::Download)
            }
            Self::DefaultFolder(kind) => Some(*kind),
            _ => None,
        }
    }

    fn purpose(&self, files: &FileDrawer) -> Result<file_picker::Purpose> {
        use file_picker::Purpose;
        match self {
            Self::UploadFiles(parent) | Self::UploadFolder(parent) => {
                ensure!(
                    files.directory.as_ref() == Some(parent),
                    "The directory changed. Select the file operation again."
                );
                Ok(if matches!(self, Self::UploadFolder(_)) {
                    Purpose::UploadFolder
                } else {
                    Purpose::UploadFiles
                })
            }
            Self::Download(target, verification) => files
                .download_target(target, verification.is_some())?
                .purpose(),
            Self::DownloadMarked => {
                files.marked_entries()?;
                Ok(Purpose::DownloadFolder)
            }
            Self::DownloadSearch(serial) => {
                files.search_download_selection(*serial)?;
                Ok(Purpose::SaveSearchResults)
            }
            Self::DefaultFolder(kind) => Ok(Purpose::SftpStartFolder(*kind)),
            Self::ComparePreview(_) => Ok(Purpose::CompareLocalFile),
            Self::LocalFolderReference(revision) => {
                ensure!(
                    files.can_report_folder(*revision),
                    "The remote folder listing changed"
                );
                Ok(Purpose::CompareLocalFolder)
            }
        }
    }
}

#[derive(Clone)]
enum DocumentRequest {
    Preview(PreviewKind),
    Compare(Weak<WindowReference>),
}

#[derive(Clone, Copy)]
pub enum PickerOpen {
    Preview(LogStart),
    Resume(SourcePosition),
    Reveal,
}

impl PickerOpen {
    fn request(self, kind: impl FnOnce(LogStart) -> PreviewKind) -> Option<DocumentRequest> {
        match self {
            Self::Preview(start) => Some(DocumentRequest::Preview(kind(start))),
            Self::Resume(last) => Some(DocumentRequest::Preview(PreviewKind::Text(Some(last)))),
            Self::Reveal => None,
        }
    }
}

fn next_comparison_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_REFERENCE: AtomicU64 = AtomicU64::new(1);
    NEXT_REFERENCE.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy)]
pub enum FolderNavigation {
    Refresh,
    Up,
    Ancestor(usize),
}

enum RevealTarget {
    Navigation(FolderNavigation),
    UploadCopied(uploads::PendingCopy),
    Existing(String),
    Preview(String, DocumentRequest),
    CompareFolder {
        path: String,
        expected: Weak<WindowFolderReference>,
    },
    Changed(EntryChange),
}
impl RevealTarget {
    fn name(&self) -> Option<&str> {
        Some(match self {
            Self::Existing(name) | Self::Preview(name, _) => name,
            Self::CompareFolder { .. } | Self::Navigation(_) | Self::UploadCopied(_) => {
                return None;
            }
            Self::Changed(change) => change.name(),
        })
    }
}

#[derive(Clone, Copy)]
pub enum CopyFileMode {
    ToFolder,
    Duplicate,
}

struct EntryDialog {
    serial: u64,
    parent: Option<String>,
    name: String,
    resume_download: bool,
    destination_picker: Option<destination::Picker>,
    action: EditAction,
}

enum EditAction {
    GoToFolder {
        revision: u64,
    },
    CompareFolder {
        revision: u64,
        expected: Weak<WindowFolderReference>,
        base: Option<String>,
    },
    OpenFile {
        view: DocumentView,
        revision: u64,
        base: Option<String>,
        line: String,
    },
    RestoreCopy(Arc<vscode::recent::LocalReview>),
    Create,
    Rename(ListedEntry),
    RenameSearch(u64, FilenameMatch),
    RenameMarked(rename_batch::Review),
    UploadCopied(uploads::Copied),
    Move(FileTarget, Option<EntryKind>),
    Copy(FileTarget, CopyFileMode),
    FolderBatch(FolderBatchKind, FolderBatchOrigin, Vec<FilenameMatch>),
    VerifyDownload(FileTarget),
    Delete(FileTarget, EntryKind),
}

impl EditAction {
    fn uses_folder_picker(&self) -> bool {
        matches!(
            self,
            Self::RestoreCopy(_)
                | Self::Move(..)
                | Self::FolderBatch(FolderBatchKind::Move | FolderBatchKind::Copy, ..)
                | Self::Copy(_, CopyFileMode::ToFolder)
        )
    }

    fn original(&self) -> Option<&ListedEntry> {
        match self {
            Self::GoToFolder { .. }
            | Self::CompareFolder { .. }
            | Self::OpenFile { .. }
            | Self::RestoreCopy(_)
            | Self::Create
            | Self::VerifyDownload(_)
            | Self::RenameSearch(..)
            | Self::RenameMarked(..)
            | Self::UploadCopied(_)
            | Self::FolderBatch(..)
            | Self::Move(FileTarget::Search(..), _)
            | Self::Copy(FileTarget::Search(..), _)
            | Self::Delete(FileTarget::Search(..), _) => None,
            Self::Rename(entry)
            | Self::Move(FileTarget::Listed(entry), _)
            | Self::Copy(FileTarget::Listed(entry), _)
            | Self::Delete(FileTarget::Listed(entry), _) => Some(entry),
        }
    }

    fn search_hit(&self) -> Option<(u64, &FilenameMatch)> {
        match self {
            Self::RenameSearch(serial, hit)
            | Self::Move(FileTarget::Search(serial, hit), _)
            | Self::Copy(FileTarget::Search(serial, hit), _)
            | Self::Delete(FileTarget::Search(serial, hit), _) => Some((*serial, hit)),
            _ => None,
        }
    }
}

impl EntryDialog {
    // Colons are valid in a remote name. Only split a location on explicit
    // request, and never reinterpret a separately entered line number.
    fn suggested_location(&self) -> Option<(&str, SourcePosition)> {
        let EditAction::OpenFile {
            view, base, line, ..
        } = &self.action
        else {
            return None;
        };
        if !line.trim().is_empty() || self.name.len() > 4096 || self.name.contains(char::is_control)
        {
            return None;
        }
        let (path, position) = match w11term::hints::selected_file_position(&self.name) {
            Some((path, Some(position))) => (path, position),
            // Explicit SFTP paths also include bare filenames and literal
            // characters that the terminal's automatic hints deliberately skip.
            _ => {
                let (path, digits) = self.name.rsplit_once(':')?;
                let last = decimal_position(digits)?;
                if let Some((base, preceding)) = path.rsplit_once(':')
                    && !preceding.is_empty()
                    && preceding.bytes().all(|b| b.is_ascii_digit())
                {
                    (
                        base,
                        SourcePosition {
                            line: decimal_position(preceding)?,
                            column: Some(last),
                        },
                    )
                } else {
                    (path, last.into())
                }
            }
        };
        if path.starts_with('~') || view.is_image(path) {
            return None;
        }
        document_path(path, base.as_deref()).ok()?;
        Some((path, view.editable_position(position)))
    }

    fn use_source_location(&mut self, original: &str) {
        if self.name != original {
            return;
        }
        let Some((path, number)) = self.suggested_location() else {
            return;
        };
        self.name = path.to_owned();
        if let EditAction::OpenFile { line, .. } = &mut self.action {
            *line = number.to_string();
        }
    }

    fn check_destination_folder(&self, folder: &str) -> Result<()> {
        let check = |parent: &str, name: &str, kind| {
            ensure!(
                folder.trim_end_matches('/') != parent.trim_end_matches('/'),
                "Choose a destination different from the containing folder of {name}"
            );
            if kind == Some(EntryKind::Directory) {
                let path = entry_path(parent, name)?;
                ensure!(
                    folder != path
                        && !folder
                            .strip_prefix(&path)
                            .is_some_and(|suffix| suffix.starts_with('/')),
                    "A folder cannot be moved into itself or one of its descendants"
                );
            }
            Ok(())
        };
        match &self.action {
            EditAction::RestoreCopy(_) => {
                ensure!(
                    folder.starts_with('/')
                        && !folder.contains('\\')
                        && !folder.chars().any(char::is_control),
                    "Choose an absolute remote folder without backslashes or control characters"
                );
                Ok(())
            }
            EditAction::Move(target, kind) => check(target.parent(), target.name(), *kind),
            EditAction::Copy(target, CopyFileMode::ToFolder) => {
                check(target.parent(), target.name(), Some(EntryKind::File))
            }
            EditAction::FolderBatch(_, _, hits) => {
                for hit in hits {
                    check(&hit.parent, &hit.name, hit.kind)?;
                }
                Ok(())
            }
            _ => bail!("Open a file action before choosing its destination"),
        }
    }

    fn destination(&self) -> Result<String> {
        let parent = || self.parent.as_deref().context("Missing remote directory");
        match &self.action {
            EditAction::OpenFile {
                view, base, line, ..
            } => {
                let path = document_path(&self.name, base.as_deref())?;
                view.parse_position(&path, line)?;
                Ok(path)
            }
            EditAction::CompareFolder { base, .. } => {
                comparison_folder_path(&self.name, base.as_deref())
            }
            EditAction::GoToFolder { .. } => {
                ensure!(!self.name.is_empty(), "Enter a remote folder path");
                ensure!(!self.name.contains('\0'), "A path cannot contain NUL");
                if self.name.starts_with('/') {
                    Ok(self.name.clone())
                } else {
                    let directory = self
                        .parent
                        .as_deref()
                        .context("Enter an absolute path until a remote directory is open")?;
                    // Let the server resolve dot components and symlinks; shell syntax is literal.
                    let slash = if directory.ends_with('/') { "" } else { "/" };
                    Ok(format!("{directory}{slash}{}", self.name))
                }
            }
            EditAction::Rename(original) if self.name == original.name => {
                bail!("Enter a different name")
            }
            EditAction::RenameSearch(_, hit) if self.name == hit.name => {
                bail!("Enter a different name")
            }
            EditAction::Copy(target, CopyFileMode::Duplicate) => {
                ensure!(self.name != target.name(), "Enter a different name");
                entry_path(parent()?, &self.name)
            }
            EditAction::FolderBatch(FolderBatchKind::Delete, ..) => Ok(String::new()),
            EditAction::RestoreCopy(_)
            | EditAction::Move(..)
            | EditAction::FolderBatch(..)
            | EditAction::Copy(_, CopyFileMode::ToFolder) => {
                ensure!(
                    !self.name.trim().is_empty()
                        && !self.name.contains('\\')
                        && !self.name.chars().any(char::is_control),
                    "Enter a remote folder path without backslashes or control characters"
                );
                let folder = if self.name.starts_with('/') {
                    self.name.clone()
                } else {
                    format!("{}/{}", parent()?.trim_end_matches('/'), self.name)
                };
                let trimmed = folder.trim_end_matches('/');
                let folder = if trimmed.is_empty() { "/" } else { trimmed };
                self.check_destination_folder(folder)?;
                Ok(folder.to_owned())
            }
            EditAction::RenameMarked(_) => bail!("Confirm the rename from its preview"),
            EditAction::UploadCopied(_) => Ok(parent()?.to_owned()),
            EditAction::Delete(target, _) => delete_path(parent()?, target.name()),
            EditAction::VerifyDownload(_) => normalize_sha256(&self.name),
            EditAction::Rename(_) | EditAction::RenameSearch(..) | EditAction::Create => {
                entry_path(parent()?, &self.name)
            }
        }
    }
}

enum EntryChange {
    CreateFolder(String),
    Rename {
        from: String,
        to: String,
    },
    Move {
        name: String,
        directory: String,
    },
    Copy {
        name: String,
        directory: String,
        size: Option<u64>,
    },
    Delete(String),
}
impl EntryChange {
    fn name(&self) -> &str {
        match self {
            Self::CreateFolder(name)
            | Self::Move { name, .. }
            | Self::Copy { name, .. }
            | Self::Delete(name) => name,
            Self::Rename { to, .. } => to,
        }
    }
    fn description(&self) -> String {
        match self {
            Self::CreateFolder(name) => format!("creation of {name}"),
            Self::Delete(name) => format!("deletion of {name}"),
            Self::Rename { from, to } => format!("rename of {from} to {to}"),
            Self::Move { name, directory } => format!("move of {name} to {directory}"),
            Self::Copy {
                name, directory, ..
            } => format!("copy of {name} to {directory}"),
        }
    }
    fn completed(&self) -> String {
        match self {
            Self::CreateFolder(name) => format!("Created folder {name}"),
            Self::Delete(name) => format!("Deleted {name}"),
            Self::Rename { from, to } => format!("Renamed {from} to {to}"),
            Self::Move { name, directory } => format!("Moved {name} to {directory}"),
            Self::Copy {
                name, directory, ..
            } => format!("Copied {name} to {directory}"),
        }
    }
    fn error(&self, error: &str) -> String {
        match self {
            Self::CreateFolder(name) => format!("Could not create folder {name}: {error}"),
            Self::Delete(name) => format!("Could not delete {name}: {error}"),
            Self::Rename { from, to } => format!("Rename {from} to {to}: {error}"),
            Self::Move { name, directory } => format!("Move {name} to {directory}: {error}"),
            Self::Copy {
                name, directory, ..
            } => format!("Copy {name} to {directory}: {error}"),
        }
    }
}

enum Step {
    Canonical(Option<HistoryDirection>),
    Listing(String, Option<HistoryDirection>),
    IdentifyDelete(ListedEntry),
    Preview(u64),
    Log(u64),
    CompareReference(u64, preview::ComparisonReference),
    RefreshComparison(u64, u64),
    OpenLinkTarget(u64),
    FolderReport(u64),
    CheckMissingFolders(u64),
    CopyMissing(u64),
    PinnedCopy(pinned_copy::Running),
    RevealCompared(u64, u64),
    VerifyCompared(u64),
    ReadComparedText(u64),
    Permissions(u64, u32),
    MoveDestination(u64, u64),
    FolderBatch(folder_batch::Batch),
    RenamePreflight(folder_batch::Batch),
    Search(u64, Option<String>),
    SaveText(editor::Save),
    RefreshText(editor::Refresh),
    OpenRecentCopy(recent_copies::Open),
    CompareRecentCopy(recent_copies::LiveRequest),
    Transfer(TransferFile),
    Change {
        parent: String,
        change: EntryChange,
        search_origin: Option<(u64, FilenameMatch)>,
    },
}

impl Step {
    fn timeout(&self, operation: &Operation, cancel: Option<&TransferCancel>) -> Duration {
        let seconds = match self {
            Self::MoveDestination(..) => 30,
            Self::Transfer(_) => TRANSFER_TIMEOUT,
            _ if cancel.is_some()
                && matches!(
                    operation,
                    Operation::CaptureLog {
                        output: Some(_),
                        ..
                    } | Operation::Sha256 {
                        max_bytes: None,
                        ..
                    } | Operation::HashFolderReference { .. }
                        | Operation::VerifyComparedFile { .. }
                        | Operation::VerifySavedComparedFile { .. }
                ) =>
            {
                TRANSFER_TIMEOUT
            }
            _ => DEFAULT_TIMEOUT,
        };
        Duration::from_secs(seconds)
    }
}

enum TransferFile {
    Upload {
        name: String,
        remote: String,
        local: PathBuf,
        atomic: bool,
    },
    UploadFolder {
        remote: String,
        local: PathBuf,
    },
    Download {
        remote: String,
        resume: bool,
        local: PathBuf,
    },
    DownloadFolder {
        remote: String,
        local: PathBuf,
        selected: bool,
    },
}

fn counted(amount: u64, singular: &str) -> String {
    let ending = if amount == 1 { "" } else { "s" };
    format!("{amount} {singular}{ending}")
}

fn download_folder_subject(remote: &str, selected: bool) -> String {
    if selected {
        format!("marked results from {remote}")
    } else {
        remote.to_owned()
    }
}

impl TransferFile {
    fn paths(&self) -> (TransferOperation, &str, &Path) {
        match self {
            Self::Upload { remote, local, .. } => (TransferOperation::UploadFile, remote, local),
            Self::UploadFolder { remote, local } => {
                (TransferOperation::UploadFolder, remote, local)
            }
            Self::Download { remote, local, .. } => {
                (TransferOperation::DownloadFile, remote, local)
            }
            Self::DownloadFolder { remote, local, .. } => {
                (TransferOperation::DownloadFolder, remote, local)
            }
        }
    }

    fn downloaded_item(&self) -> Option<SavedDownload> {
        match self {
            Self::Download { local, .. } => Some(SavedDownload::File(Arc::from(local.as_path()))),
            Self::DownloadFolder { local, .. } => {
                Some(SavedDownload::Folder(Arc::from(local.as_path())))
            }
            _ => None,
        }
    }

    fn is_download(&self) -> bool {
        matches!(self, Self::Download { .. } | Self::DownloadFolder { .. })
    }

    fn outcome(&self, reply: &Value) -> String {
        let bytes = &reply["bytes_transferred"];
        match (self, reply["cancelled"].as_bool() == Some(true)) {
            (Self::Upload { remote, atomic, .. }, true) => {
                let path = reply["remote"].as_str().unwrap_or(remote);
                if *atomic {
                    format!(
                        "Cancelled atomic upload of {path} ({bytes} bytes acknowledged). The destination was left in place."
                    )
                } else if reply["remote_may_be_partial"] == true {
                    format!(
                        "Cancelled upload of {path} ({bytes} bytes acknowledged). The remote file may be incomplete."
                    )
                } else {
                    format!(
                        "Cancelled upload of {path} before opening the remote file ({bytes} bytes acknowledged)."
                    )
                }
            }
            (Self::Download { remote, .. }, true) if reply["partial_file"].is_string() => {
                format!(
                    "Cancelled download of {remote}. {bytes} bytes kept. Use the same destination and SHA-256 to resume."
                )
            }
            (Self::Download { remote, .. }, true) => {
                format!(
                    "Cancelled download of {remote} ({bytes} bytes written to the temporary file)."
                )
            }
            (
                Self::DownloadFolder {
                    remote, selected, ..
                },
                true,
            ) => format!(
                "Cancelled download of {} ({bytes} bytes written to the temporary folder).",
                download_folder_subject(remote, *selected),
            ),
            (Self::UploadFolder { remote, .. }, true) => {
                let destination = reply["resolved_remote"].as_str().unwrap_or(remote);
                let outcome = if reply["remote_may_be_partial"] == true {
                    "The remote folder may be incomplete."
                } else {
                    "The remote folder was not created."
                };
                format!(
                    "Cancelled upload of {destination} ({} completed, {} acknowledged). {outcome}",
                    counted(reply["files"].as_u64().unwrap_or_default(), "file"),
                    counted(bytes.as_u64().unwrap_or_default(), "byte"),
                )
            }
            (Self::UploadFolder { remote, .. }, false) => format!(
                "Uploaded folder {} ({}, {}, {}, {} skipped).",
                reply["resolved_remote"].as_str().unwrap_or(remote),
                counted(reply["files"].as_u64().unwrap_or_default(), "file"),
                counted(reply["directories"].as_u64().unwrap_or_default(), "folder"),
                counted(bytes.as_u64().unwrap_or_default(), "byte"),
                reply["skipped"],
            ),
            (Self::Upload { name, .. }, false) => format!("Uploaded {name} ({bytes} bytes)"),
            (Self::Download { remote, .. }, false) if reply["sha256"].is_string() => {
                if let Some(offset) = reply["resumed_from"].as_u64().filter(|offset| *offset > 0) {
                    format!(
                        "Downloaded {remote} ({bytes} bytes). SHA-256 verified. Resumed at byte {offset}."
                    )
                } else {
                    format!("Downloaded {remote} ({bytes} bytes). SHA-256 verified.")
                }
            }
            (Self::Download { remote, .. }, false) => {
                format!("Downloaded {remote} ({bytes} bytes)")
            }
            (
                Self::DownloadFolder {
                    remote,
                    local,
                    selected,
                },
                false,
            ) => {
                format!(
                    "Downloaded {} to {} ({} files, {bytes} bytes, {} links or special files skipped).",
                    download_folder_subject(remote, *selected),
                    local.display(),
                    reply["files"],
                    reply["skipped"]
                )
            }
        }
    }

    fn interrupted(&self, bytes: u64) -> String {
        match self {
            Self::Upload {
                remote,
                atomic: true,
                ..
            } => format!(
                "Atomic upload of {remote} was interrupted after at least {bytes} bytes. Check the destination and any temporary upload before trying again."
            ),
            Self::Upload { remote, .. } => format!(
                "Upload of {remote} was interrupted with at least {bytes} bytes acknowledged. The remote file may be incomplete."
            ),
            Self::UploadFolder { remote, .. } => format!(
                "Upload of {remote} was interrupted with at least {bytes} bytes acknowledged. The remote folder may be incomplete."
            ),
            Self::Download {
                remote,
                resume: true,
                ..
            } => format!(
                "Download of {remote} interrupted. Check the destination, then use the same path and SHA-256 to resume."
            ),
            Self::Download {
                remote,
                resume: false,
                ..
            } => format!(
                "Download of {remote} was interrupted with at least {bytes} bytes written to the temporary file. The outcome is unknown. Check the local destination."
            ),
            Self::DownloadFolder {
                remote,
                local,
                selected,
            } => format!(
                "Download of {} was interrupted with at least {bytes} bytes written to the temporary folder. The outcome is unknown. Check {}.",
                download_folder_subject(remote, *selected),
                local.display()
            ),
        }
    }

    fn reconnect_status(
        &self,
        reply: &mut oneshot::Receiver<Result<Value, String>>,
        bytes: u64,
        queue: &mut TransferQueue,
    ) -> (String, transfer_queue::FinishedTransfer, TransferOutcome) {
        use TransferOutcome::*;
        let (mut status, outcome) = match reply.try_recv() {
            Ok(Ok(result)) => {
                let item_outcome = if result["cancelled"] == true {
                    Cancelled
                } else {
                    Completed
                };
                queue.settle_item(self, item_outcome, Some(&result));
                let outcome = if item_outcome == Cancelled {
                    Cancelled
                } else if queue.completed >= queue.total {
                    Completed
                } else if queue.remaining.is_empty() {
                    Cancelled
                } else {
                    Interrupted
                };
                (
                    format!(
                        "{} SSH reconnected. Refresh to browse.",
                        self.outcome(&result)
                    ),
                    outcome,
                )
            }
            Ok(Err(error)) => {
                queue.settle_item(self, Failed, None);
                let message = match self {
                    Self::UploadFolder { remote, .. } => {
                        format!("Could not upload folder {remote}: {error}")
                    }
                    _ => error,
                };
                (message, Failed)
            }
            Err(_) => {
                queue.settle_item(self, Interrupted, None);
                (
                    format!(
                        "SSH reconnected. {} Refresh to browse.",
                        self.interrupted(bytes)
                    ),
                    Interrupted,
                )
            }
        };
        let saved = queue.finish(&mut status);
        (status, saved, outcome)
    }
}

pub(super) struct TransferView<'a> {
    pub(super) id: TransferId,
    pub(super) operation: TransferOperation,
    pub(super) remote: Option<&'a str>,
    pub(super) progress: Option<TransferProgress>,
    pub(super) batch: Option<TransferBatchProgress>,
    pub(super) state: TransferPhase,
}

pub(super) fn transfer_progress_views(p: TransferProgress) -> (View, View) {
    let mut bar = ProgressBar::new().is_indeterminate(p.total.is_none());
    if let Some(total) = p.total {
        bar = bar
            .maximum(total.max(1) as f64)
            .value(p.bytes.min(total) as f64);
    }
    let text = match (p.files, p.total) {
        (Some(files), _) => format!(
            "{} completed, {} acknowledged",
            counted(files, "file"),
            counted(p.bytes, "byte")
        ),
        (None, Some(total)) => format!("{} / {total} bytes", p.bytes),
        (None, None) => format!("{} bytes", p.bytes),
    };
    (bar.into(), TextBlock::new().text(text).into())
}

struct ActiveTransfer {
    id: TransferId,
    cancel: TransferCancel,
    progress: watch::Receiver<TransferProgress>,
}

impl ActiveTransfer {
    fn cancel(&self, id: TransferId, queue: &mut TransferQueue) -> bool {
        if self.id != id || self.cancel.is_cancelled() {
            return false;
        }
        queue.remaining.clear();
        self.cancel.cancel();
        true
    }
}

struct Pending {
    step: Step,
    reply: oneshot::Receiver<Result<Value, String>>,
    transfer: Option<ActiveTransfer>,
    search_progress: Option<watch::Receiver<SearchProgress>>,
    destination: Rc<RefCell<LocalSender<Message>>>,
    _timer: crate::ui_timer::RetryTimer,
}

impl Pending {
    fn new(
        pane: u64,
        step: Step,
        reply: oneshot::Receiver<Result<Value, String>>,
        transfer: Option<ActiveTransfer>,
        search_progress: Option<watch::Receiver<SearchProgress>>,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<Self> {
        let destination = Rc::new(RefCell::new(context.sender()));
        let tick = destination.clone();
        let timer = crate::ui_timer::RetryTimer::new(move || {
            tick.borrow().send(Message::Files(FileAction::Tick(pane)));
        })?;
        Ok(Self {
            step,
            reply,
            transfer,
            search_progress,
            destination,
            _timer: timer,
        })
    }
}

fn remote_child(directory: &str, name: &str) -> Result<String> {
    ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0']),
        "Invalid remote filename"
    );
    Ok(format!("{}/{}", directory.trim_end_matches('/'), name))
}

fn entry_path(parent: &str, name: &str) -> Result<String> {
    // Windows SFTP servers can interpret a backslash as a path separator, too.
    ensure!(
        !name.trim().is_empty() && !name.contains('\\') && !name.chars().any(char::is_control),
        "Enter one name without path separators or control characters"
    );
    remote_child(parent, name)
}

fn decimal_position(number: &str) -> Option<NonZeroUsize> {
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

fn document_position(text: &str) -> Result<Option<SourcePosition>> {
    let Some((line, column)) = text.trim().split_once(':') else {
        return Ok(document_line_number(text)?.map(Into::into));
    };
    const INVALID: &str = "Enter a positive line and column, such as 42:8";
    Ok(Some(SourcePosition {
        line: decimal_position(line).context(INVALID)?,
        column: Some(decimal_position(column).context(INVALID)?),
    }))
}

fn document_line_number(text: &str) -> Result<Option<NonZeroUsize>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    const INVALID: &str = "Enter a positive line number or leave it blank";
    decimal_position(text).map(Some).context(INVALID)
}

fn absolute_document_path(input: &str, base: Option<&str>) -> Result<String> {
    ensure!(
        !input.contains('\\') && !input.chars().any(char::is_control),
        "Use forward slashes and omit control characters"
    );
    ensure!(!input.contains("//"), "Use a single slash between folders");
    Ok(if input.starts_with('/') {
        input.to_owned()
    } else {
        let folder = base
            .filter(|s| s.starts_with('/'))
            .context("Enter an absolute remote path")?;
        format!("{}/{input}", folder.trim_end_matches('/'))
    })
}

fn comparison_folder_path(input: &str, base: Option<&str>) -> Result<String> {
    ensure!(!input.trim().is_empty(), "Enter a remote folder path");
    let path = absolute_document_path(input, base)?;
    w11term::profiles::bookmark_directory(&path)
        .map(str::to_owned)
        .context("Use a folder path without . or .. components")
}

fn check_comparison_directory(requested: &str, resolved: &str) -> Result<()> {
    ensure!(
        w11term::profiles::bookmark_directory(resolved) == Some(requested),
        "This folder resolves to {}. Review the resolved path before comparing.",
        w11term::diagnostic_text::approval_text(resolved)
    );
    Ok(())
}

fn document_path(input: &str, base: Option<&str>) -> Result<String> {
    ensure!(!input.is_empty(), "Enter a remote file path");
    let path = absolute_document_path(input, base)?;
    let (parent, name) = path.rsplit_once('/').context("Enter a remote file path")?;
    ensure!(!matches!(name, "" | "." | ".."), "Include the filename");
    entry_path(parent, name)
}

fn suggested_duplicate_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, suffix)) if !stem.is_empty() && !suffix.is_empty() => {
            format!("{stem} copy.{suffix}")
        }
        _ => format!("{name} copy"),
    }
}

fn delete_path(parent: &str, name: &str) -> Result<String> {
    ensure!(
        parent.starts_with('/')
            && !parent.contains("//")
            && !parent.contains('\\')
            && !parent.chars().any(char::is_control)
            && (parent == "/"
                || parent.strip_suffix('/').unwrap_or(parent)[1..]
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")),
        "A delete requires an absolute, unambiguous remote directory. Refresh the drawer."
    );
    entry_path(parent, name)
}

// The SFTP response can already be ready when the reconnect frame reaches
// the UI before its polling timer. Keep a known result without resubmission.
fn change_reconnect_status(
    change: &EntryChange,
    reply: &mut oneshot::Receiver<Result<Value, String>>,
) -> String {
    match reply.try_recv() {
        Ok(Ok(_)) => format!(
            "{} before SSH reconnected. Refresh to browse.",
            change.completed()
        ),
        Ok(Err(error)) => change.error(&error),
        // An admitted worker request has a PendingReply guard that explicitly
        // delivers an unknown-outcome error if the worker stops in flight.
        Err(oneshot::error::TryRecvError::Closed) => {
            format!("SSH reconnected before {} started.", change.description())
        }
        Err(oneshot::error::TryRecvError::Empty) => format!(
            "SSH reconnected during {}. The outcome is unknown. Refresh to check.",
            change.description()
        ),
    }
}

/// OSC 7 is a path hint for the existing SFTP connection. Preserve the raw
/// authority: a URL library can normalize an explicit "localhost" to "".
pub(super) fn shell_directory(report: Option<&str>, host: &str) -> Option<String> {
    let raw = report?;
    let (scheme, rest) = raw.split_once("://")?;
    let (authority, path) = rest.split_once('/')?;
    if !scheme.eq_ignore_ascii_case("file")
        || raw.chars().any(char::is_control)
        || raw.contains(['?', '#', '\\'])
    {
        return None;
    }
    if !authority.is_empty() {
        fn ip(value: &str) -> Option<std::net::IpAddr> {
            value
                .strip_prefix('[')
                .and_then(|v| v.strip_suffix(']'))
                .unwrap_or(value)
                .parse()
                .ok()
        }
        let matches = match (ip(authority), ip(host)) {
            (Some(a), Some(b)) => a == b,
            _ => authority
                .trim_end_matches('.')
                .eq_ignore_ascii_case(host.trim_end_matches('.')),
        };
        if !matches || authority.contains(['@', '%']) {
            return None;
        }
    }
    let mut decoded = Vec::with_capacity(path.len() + 1);
    decoded.push(b'/');
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            let value = (high * 16 + low) as u8;
            if value == b'/' {
                return None;
            }
            value
        } else {
            byte
        };
        decoded.push(byte);
    }
    let path = String::from_utf8(decoded).ok()?;
    if path.starts_with("//")
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        None
    } else {
        Some(path)
    }
}

fn directory_entries(reply: &Value, order: SortOrder) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut names = std::collections::HashSet::new();
    for item in reply["entries"]
        .as_array()
        .context("Missing SFTP directory listing")?
    {
        let name = item["filename"].as_str().context("Missing SFTP filename")?;
        if name == "." || name == ".." {
            continue;
        }
        remote_child("/", name)?;
        ensure!(names.insert(name), "SFTP returned a duplicate filename");
        let attrs = &item["attrs"];
        let kind = ListedKind::from_attrs(attrs);
        entries.push(Entry {
            name: name.to_owned(),
            kind,
            mtime: attrs["mtime"]
                .as_u64()
                .and_then(|time| time.try_into().ok()),
            size: match kind {
                ListedKind::Known(EntryKind::File) => attrs["size"].as_u64(),
                _ => None,
            },
        });
    }
    order.sort(&mut entries);
    Ok(entries)
}

fn listing_size_label(bytes: u64) -> String {
    byte_size_label(u128::from(bytes))
}

fn byte_size_label(bytes: u128) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    const UNITS: [&str; 9] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "ZiB", "YiB"];
    let last_unit = (UNITS.len() - 1) as u32;
    let power = (bytes.ilog2() / 10).min(last_unit);
    let scale = 1_u128 << (power * 10);
    let tenths = (bytes / scale) * 10 + ((bytes % scale) * 10 + scale / 2) / scale;
    let (power, tenths) = if tenths == 10240 && power < last_unit {
        (power + 1, 10)
    } else {
        (power, tenths)
    };
    let unit = UNITS[power as usize];
    if tenths.is_multiple_of(10) {
        format!("{} {unit}", tenths / 10)
    } else {
        format!("{}.{} {unit}", tenths / 10, tenths % 10)
    }
}

fn dialog_filename(remote: &str) -> &str {
    let leaf = remote.rsplit('/').next().unwrap_or("");
    if validate_download_name(leaf).is_ok() {
        leaf
    } else {
        "download"
    }
}

impl FileDrawer {
    pub(super) fn keyboard_search(&self, pane: u64) -> Option<SearchField> {
        if let Some(field) = self
            .preview_change_field()
            .or_else(|| self.folder_change_field())
        {
            return Some(field);
        }
        if let Some(serial) = self.log_preview_serial() {
            return Some(SearchField::FileLog(pane, self.generation, serial));
        }
        if let Some(serial) = self
            .text_preview_serial()
            .or_else(|| self.byte_preview_serial())
        {
            return Some(SearchField::FilePreview(pane, self.generation, serial));
        }
        self.search_serial()
            .map(|serial| SearchField::Files(pane, self.generation, serial))
    }

    pub(super) fn filter_editing(&self) -> bool {
        self.filter_input.is_some()
    }

    pub(super) fn end_filter_edit(&mut self) {
        if self.filter_input.take().is_some() {
            self.filter_show_help = false;
            self.cached.get_mut().take();
        }
    }

    fn update_matches(&mut self) {
        self.matches.clear();
        if !self.filter.is_empty() {
            let needle = self.filter.to_lowercase();
            let pattern = self
                .filter_fuzzy
                .then(|| command_palette::query::Query::names_and_details(&self.filter));
            self.matches
                .extend(self.entries.iter().enumerate().filter_map(|(i, entry)| {
                    let folded = entry.name.to_lowercase();
                    let matches = if let Some(pattern) = &pattern {
                        pattern
                            .rank_fields([(&entry.name, &folded, true)])
                            .is_some()
                    } else {
                        folded.contains(&needle)
                    };
                    matches.then_some(i)
                }));
        }
    }

    fn matching_entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        let unfiltered = self.filter.is_empty();
        let len = if unfiltered {
            self.entries.len()
        } else {
            self.matches.len()
        };
        (0..len).map(move |i| &self.entries[if unfiltered { i } else { self.matches[i] }])
    }

    fn page_entries(&self) -> impl Iterator<Item = &Entry> {
        self.matching_entries()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
    }

    fn set_filter(&mut self, filter: String) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.filter_changed();
    }

    fn set_filter_fuzzy(&mut self, enabled: bool) {
        if self.filter_fuzzy != enabled {
            self.filter_fuzzy = enabled;
            self.filter_changed();
        }
    }

    fn filter_changed(&mut self) {
        self.filter_revision = self.filter_revision.wrapping_add(1);
        self.update_matches();
        self.page = 0;
        if self.selected.is_some()
            && !self
                .page_entries()
                .any(|e| Some(&e.name) == self.selected.as_ref())
        {
            self.selected = None;
        }
    }

    fn set_page(&mut self, page: usize) {
        let last_page = self.matching_entries().len().saturating_sub(1) / PAGE_SIZE;
        self.page = page.min(last_page);
        self.selected = None;
    }

    pub(super) fn entry_dialog_open(&self) -> bool {
        self.dialog.is_some()
            || self.copy_review.is_some()
            || self.preview.is_some()
            || self.folder_report.is_some()
            || self.recent_copies.is_some()
            || self.editor.as_ref().is_some_and(editor::Editor::is_open)
    }

    pub(super) fn entry_dialog_key(&self) -> String {
        if let Some(review) = &self.copy_review {
            return format!("sftp-pinned-copy-{}", review.serial);
        }
        if let Some(recent) = &self.recent_copies {
            return recent.dialog_key("sftp-name-editor");
        }
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| matches!(dialog.action, EditAction::RestoreCopy(_)))
        {
            // The primary button closes the chooser before the editor opens.
            "sftp-restore-destination".into()
        } else {
            "sftp-name-editor".into()
        }
    }

    pub(super) fn cancel_entry_dialog(&mut self) {
        if self.copy_review.take().is_some() {
            self.cached.get_mut().take();
        }
        self.recent_copies = None;
        self.analysis_return = None;
        self.cancel_folder_report();
        if let Some(editor) = self.editor.as_mut().filter(|e| e.is_open()) {
            editor.stash();
            self.cached.get_mut().take();
        }
        self.cancel_preview();
        if self.identifying_delete() {
            self.pending.take();
            self.status.clear();
            self.cached.get_mut().take();
        }
        if self.dialog.take().is_some() {
            self.stop_destination_listing();
            self.cached.get_mut().take();
        }
    }

    fn identifying_delete(&self) -> bool {
        matches!(
            self.pending.as_ref().map(|p| &p.step),
            Some(Step::IdentifyDelete(_))
        )
    }

    fn has_entry(&self, entry: &ListedEntry) -> bool {
        self.directory.as_ref() == Some(&entry.parent)
            && self.listing_revision == entry.revision
            && self
                .page_entries()
                .any(|e| e.name == entry.name && e.kind == entry.kind)
    }

    pub(super) fn shell_origin(&self, pane: u64) -> Option<directory_split::Origin> {
        if !self.open || self.busy() || self.bookmarks.is_some() {
            return None;
        }
        let path = w11term::profiles::bookmark_directory(self.directory.as_deref()?)?;
        Some(directory_split::Origin::listing(
            pane,
            self.generation,
            path,
            self.listing_revision,
        ))
    }

    pub(super) fn search_shell_origin(
        &self,
        pane: u64,
        serial: u64,
        hit: &FilenameMatch,
    ) -> Option<directory_split::Origin> {
        if !self.open || self.busy() || self.entry_dialog_open() {
            return None;
        }
        self.search_hit_path(serial, hit).ok()?;
        directory_split::Origin::search(pane, self.generation, serial, hit)
    }

    fn check_selected(&self, entry: &ListedEntry) -> Result<()> {
        ensure!(
            self.selected.as_ref() == Some(&entry.name) && self.has_entry(entry),
            "The selection changed. Select the entry again."
        );
        Ok(())
    }

    fn selected_path(&self, entry: &ListedEntry) -> Result<String> {
        self.check_selected(entry)?;
        remote_child(&entry.parent, &entry.name)
    }

    fn checked_target_path(&self, target: &FileTarget) -> Result<String> {
        match target {
            FileTarget::Listed(entry) => {
                self.check_selected(entry)?;
                entry_path(&entry.parent, &entry.name)
            }
            FileTarget::Search(serial, hit) => self.search_hit_path(*serial, hit),
        }
    }

    fn selected_download_target<'a>(
        &self,
        entry: &'a ListedEntry,
    ) -> Result<downloads::DownloadTarget<'a>> {
        Ok(downloads::DownloadTarget {
            remote: self.selected_path(entry)?,
            name: &entry.name,
            directory: entry.kind == ListedKind::Known(EntryKind::Directory),
        })
    }

    fn download_target<'a>(
        &self,
        target: &'a FileTarget,
        verify: bool,
    ) -> Result<downloads::DownloadTarget<'a>> {
        match target {
            FileTarget::Listed(entry) => self.selected_download_target(entry),
            FileTarget::Search(serial, hit) => self.search_download_target(*serial, hit, verify),
        }
    }

    fn download_operation(
        &self,
        target: &FileTarget,
        destination: PathBuf,
        verification: Option<DownloadVerification>,
    ) -> Result<(Operation, TransferFile)> {
        self.download_target(target, verification.is_some())?
            .operation(destination, self.replace, self.preserve_mtime, verification)
    }

    fn prepare_folder_upload(
        &mut self,
        parent: &str,
        local: PathBuf,
    ) -> Result<(Operation, TransferFile)> {
        ensure!(
            self.directory.as_deref() == Some(parent),
            "The upload destination changed. Choose the folder again."
        );
        ensure!(local.is_absolute(), "Choose an absolute local folder");
        let name = local
            .file_name()
            .context("Select a folder below the drive or share root")?;
        let remote = entry_path(
            parent,
            name.to_str().context("SFTP requires a UTF-8 folder name")?,
        )?;
        self.status = format!("Uploading folder {remote}…");
        Ok((
            Operation::PutDir {
                local: local.clone(),
                remote: remote.clone(),
                preserve_times: self.preserve_upload_times,
            },
            TransferFile::UploadFolder { remote, local },
        ))
    }

    fn path_to_copy(&self, revision: u64, entry: Option<&ListedEntry>) -> Option<String> {
        if !self.open
            || self.busy()
            || self.bookmarks.is_some()
            || self.listing_revision != revision
        {
            return None;
        }
        match entry {
            Some(entry) => self.selected_path(entry).ok(),
            None => self.directory.clone(),
        }
    }

    fn draft_arguments(&self, revision: u64, paths: &DraftPaths) -> Result<String> {
        if let DraftPaths::Search(version, selection) = paths {
            ensure!(
                self.open && !self.busy() && self.listing_revision == revision,
                "The current listing changed. Choose paths again."
            );
            return self
                .search
                .as_ref()
                .context("The search closed.")?
                .draft_arguments(*version, selection);
        }
        ensure!(self.search.is_none(), "Return to the file listing first.");
        let entry = match paths {
            DraftPaths::Selected(entry) => {
                ensure!(
                    self.marked_downloads.is_none(),
                    "Reopen the path menu after changing selection mode."
                );
                Some(entry)
            }
            _ => None,
        };
        let path = self
            .path_to_copy(revision, entry)
            .ok_or_else(|| anyhow!("The listing or selection changed. Reopen the path menu."))?;
        if let DraftPaths::Marked(marks) = paths {
            return self.marked_arguments(&path, *marks).map(|(_, args)| args);
        }
        Ok(w11term::ssh::posix_shell_path(&path)?.into_owned())
    }

    pub(super) fn begin_parent_visit(&mut self) {
        self.command_visit = None;
        self.saved_search = None;
        self.history.begin_visit();
    }

    pub(super) fn begin_command_visit(&mut self) -> Weak<()> {
        self.begin_parent_visit();
        let visit = Arc::new(());
        let weak = Arc::downgrade(&visit);
        self.command_visit = Some(CommandVisit::History(visit));
        weak
    }

    pub(super) fn command_visit(&self) -> Option<&Arc<()>> {
        match &self.command_visit {
            Some(CommandVisit::History(visit)) => Some(visit),
            _ => None,
        }
    }

    pub(super) fn history_search_visit(&self) -> Option<&Arc<pane_picker::DirectoryVisit>> {
        match &self.command_visit {
            Some(CommandVisit::Search(visit)) => Some(visit),
            _ => None,
        }
    }

    pub(super) fn begin_directory_visit(&mut self, visit: CommandVisit) {
        self.begin_parent_visit();
        self.command_visit = Some(visit);
    }

    pub(super) fn running_visit(&self) -> Option<&Arc<pane_picker::RunningVisit>> {
        match &self.command_visit {
            Some(CommandVisit::Running(visit)) => Some(visit),
            _ => None,
        }
    }

    fn save_search_for_reveal(&mut self) {
        if let Some(search) = self.search.take() {
            self.saved_search = Some(search);
            self.history.begin_search_reveal();
        }
    }

    pub(super) fn forward_message(&self, pane: u64, generation: u64) -> Option<Message> {
        if self.entry_dialog_open()
            || self.filter_editing()
            || self.picking.is_some()
            || self.search.is_some()
        {
            return None;
        }
        let revision = self.listing_revision;
        let direction = HistoryDirection::Forward;
        self.history_target(generation, revision, direction)?;
        Some(Message::Files(FileAction::History(
            pane, generation, revision, direction,
        )))
    }

    pub(super) fn back_message(&self, pane: u64, has_parent: bool) -> Option<Message> {
        if self.entry_dialog_open() || self.filter_editing() || self.picking.is_some() {
            return None;
        }
        let generation = self.generation;
        let revision = self.listing_revision;
        let direction = HistoryDirection::Back;
        Some(Message::Files(if self.bookmarks.is_some() {
            FileAction::Bookmarks(pane, generation, bookmarks::Action::Back)
        } else if let Some(search) = &self.search {
            FileAction::Search(pane, generation, find::Action::Back(search.serial))
        } else if let Some(saved) = &self.saved_search
            && self.history.at_search_reveal()
        {
            if self.busy() || generation == 0 {
                return None;
            }
            FileAction::Search(pane, generation, find::Action::Restore(saved.serial))
        } else if (!has_parent || self.history.has_previous_in_visit())
            && self
                .history_target(generation, revision, direction)
                .is_some()
        {
            FileAction::History(pane, generation, revision, direction)
        } else if self.busy() {
            return None;
        } else {
            FileAction::Close(pane)
        }))
    }

    fn history_target(
        &self,
        generation: u64,
        revision: u64,
        direction: HistoryDirection,
    ) -> Option<&str> {
        if !self.open
            || self.directory.is_none()
            || self.busy()
            || self.bookmarks.is_some()
            || self.generation != generation
            || self.listing_revision != revision
        {
            return None;
        }
        self.history.target(direction)
    }

    fn accept_copied_entry(&mut self, directory: &str, name: &str, size: Option<u64>) {
        if self.directory.as_deref() == Some(directory) {
            self.entries.retain(|entry| entry.name != name);
            self.entries.push(Entry {
                name: name.to_owned(),
                kind: ListedKind::Known(EntryKind::File),
                mtime: None,
                size,
            });
            self.sort_order.sort(&mut self.entries);
            self.update_matches();
            self.listing_revision = self.listing_revision.wrapping_add(1);
        }
    }

    fn accept_listing(
        &mut self,
        direction: Option<HistoryDirection>,
        path: String,
        entries: Vec<Entry>,
    ) {
        let move_refresh = self
            .move_listing_refresh
            .take()
            .filter(|refresh| refresh.directory == path && self.directory.as_ref() == Some(&path));
        let marks = if move_refresh.is_some() && self.open {
            self.retained_move_marks(&entries)
        } else {
            None
        };
        self.cancel_preview();
        let position = self.listing_position(&path, direction);
        self.history.listed(&path, direction);
        self.opening_target = None;
        self.end_filter_edit();
        if self.directory.as_ref() != Some(&path) {
            self.filter.clear();
            self.filter_fuzzy = false;
        }
        self.entries = entries;
        self.listing_revision = self.listing_revision.wrapping_add(1);
        self.directory = Some(path);
        self.selected = None;
        self.marked_downloads = marks;
        if let Some(position) = position
            && self.reveal.is_none()
            && move_refresh.is_none()
        {
            position.restore(self);
        } else {
            self.update_matches();
            if let Some(refresh) = move_refresh {
                self.set_page(self.page);
                self.status = refresh.note;
            } else {
                self.page = 0;
            }
        }
        if self.status == "Reading directory…" {
            self.status.clear();
        }
        let Some(target) = self.reveal.take() else {
            return;
        };
        // A newly listed file can reuse the old name after a removal.
        if matches!(
            target,
            RevealTarget::Changed(EntryChange::Delete(_) | EntryChange::Move { .. })
        ) {
            return;
        }
        let Some(name) = target.name() else {
            return;
        };
        if let Some(i) = self.entries.iter().position(|entry| {
            entry.name == name
                && (!matches!(target, RevealTarget::Changed(EntryChange::CreateFolder(_)))
                    || entry.kind != ListedKind::Known(EntryKind::File))
        }) {
            // Reveal an explicit file, rename or newly created folder even if
            // the current filter would hide it. Prefer the filtered page.
            let index = if self.filter.is_empty() {
                i
            } else {
                self.matches.binary_search(&i).unwrap_or_else(|_| {
                    self.filter.clear();
                    self.matches.clear();
                    i
                })
            };
            self.page = index / PAGE_SIZE;
            self.selected = Some(name.into());
        } else if let RevealTarget::Changed(change) = &target {
            self.status = format!(
                "{}, but the new entry is no longer listed as expected",
                change.completed()
            );
        } else {
            self.status = format!("No entry named {name} in this directory");
        }
    }

    fn begin_edit(&mut self, parent: String, action: EditAction) -> Result<()> {
        ensure!(
            self.open && !self.busy() && self.directory.as_ref() == Some(&parent),
            "The directory changed. Open the file action again."
        );
        if let Some(entry) = action.original() {
            self.check_selected(entry)?;
            entry_path(&parent, &entry.name)?;
        }
        if let EditAction::Delete(FileTarget::Listed(entry), kind) = &action {
            delete_path(&parent, &entry.name)?;
            ensure!(
                entry.kind == ListedKind::Missing || entry.kind == ListedKind::Known(*kind),
                "The server did not identify the listed entry as the selected type"
            );
        }
        self.show_entry_dialog(Some(parent), action);
        Ok(())
    }

    fn begin_go_to_folder(&mut self, revision: u64) {
        if self.open
            && self.generation != 0
            && !self.busy()
            && self.bookmarks.is_none()
            && revision == self.listing_revision
        {
            self.end_filter_edit();
            self.show_entry_dialog(self.directory.clone(), EditAction::GoToFolder { revision });
        }
    }

    fn begin_move_entry(&mut self, target: FileTarget) -> Result<()> {
        ensure!(
            self.open && self.generation != 0 && !self.busy(),
            "Open the file drawer and select an entry to move"
        );
        self.checked_target_path(&target)?;
        let kind = match &target {
            FileTarget::Listed(entry) => match entry.kind {
                ListedKind::Known(kind) => Some(kind),
                ListedKind::Missing => None,
                ListedKind::Unsupported => bail!("Select a file, folder or link to move"),
            },
            FileTarget::Search(_, hit) => {
                Some(hit.kind.context("Select a file, folder or link to move")?)
            }
        };
        let parent = target.parent().to_owned();
        entry_path(&parent, target.name())?;
        self.end_filter_edit();
        self.show_entry_dialog(Some(parent), EditAction::Move(target, kind));
        Ok(())
    }

    fn begin_copy_entry(&mut self, target: FileTarget, mode: CopyFileMode) -> Result<()> {
        ensure!(
            self.open && self.generation != 0 && !self.busy(),
            "Open the file drawer and select a file to copy"
        );
        ensure!(
            target.is_regular_file()
                || matches!(&target, FileTarget::Listed(entry) if entry.kind == ListedKind::Missing),
            "Select a regular file to copy"
        );
        self.checked_target_path(&target)?;
        let parent = target.parent().to_owned();
        entry_path(&parent, target.name())?;
        self.end_filter_edit();
        self.show_entry_dialog(Some(parent), EditAction::Copy(target, mode));
        Ok(())
    }

    fn begin_verified_download(&mut self, target: FileTarget, digest: String) -> Result<()> {
        ensure!(
            !matches!(&target, FileTarget::Listed(entry)
                if entry.kind == ListedKind::Known(EntryKind::Directory)),
            "Choose a file to verify"
        );
        self.checked_target_path(&target)?;
        let parent = self
            .directory
            .clone()
            .context("Open a remote folder first")?;
        self.end_filter_edit();
        self.begin_edit(parent, EditAction::VerifyDownload(target))?;
        self.dialog.as_mut().unwrap().name = digest;
        Ok(())
    }

    fn show_entry_dialog(&mut self, parent: Option<String>, action: EditAction) {
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        self.dialog = Some(EntryDialog {
            serial: self.dialog_serial,
            parent,
            name: match &action {
                EditAction::VerifyDownload(_)
                | EditAction::Move(..)
                | EditAction::Copy(_, CopyFileMode::ToFolder)
                | EditAction::FolderBatch(..) => String::new(),
                EditAction::Copy(target, CopyFileMode::Duplicate) => {
                    suggested_duplicate_name(target.name())
                }
                EditAction::RenameSearch(_, hit) => hit.name.clone(),
                action => action
                    .original()
                    .map_or_else(String::new, |entry| entry.name.clone()),
            },
            resume_download: false,
            destination_picker: None,
            action,
        });
    }

    fn finish_edit(
        &mut self,
        serial: u64,
        result: ContentDialogResult,
    ) -> Result<Option<(EntryDialog, String)>> {
        if !self.dialog.as_ref().is_some_and(|e| e.serial == serial) {
            return Ok(None);
        }
        if self
            .dialog
            .as_ref()
            .is_some_and(|e| e.destination_picker.is_some())
        {
            if result != ContentDialogResult::Primary {
                self.dialog.take();
                self.stop_destination_listing();
            }
            return Ok(None);
        }
        let dialog = self.dialog.take().unwrap();
        if result != ContentDialogResult::Primary {
            return Ok(None);
        }
        ensure!(
            (self.open
                || matches!(
                    dialog.action,
                    EditAction::OpenFile { .. } | EditAction::CompareFolder { .. }
                ))
                && (dialog.action.search_hit().is_some()
                    || matches!(
                        dialog.action,
                        EditAction::FolderBatch(_, FolderBatchOrigin::Search(_), _)
                    )
                    || self.directory == dialog.parent)
                && !matches!(dialog.action, EditAction::GoToFolder { revision } | EditAction::OpenFile { revision, .. } | EditAction::CompareFolder { revision, .. } if revision != self.listing_revision),
            "The directory changed. Open the file action again."
        );
        if let Some(entry) = dialog.action.original() {
            self.check_selected(entry)?;
        }
        if let EditAction::VerifyDownload(target) = &dialog.action {
            self.checked_target_path(target)?;
        }
        if let Some((serial, hit)) = dialog.action.search_hit() {
            ensure!(
                !self.busy(),
                "Wait for the current file operation to finish"
            );
            self.search_hit_path(serial, hit)?;
        }
        if let EditAction::FolderBatch(kind, origin, hits) = &dialog.action {
            ensure!(
                !self.busy(),
                "Wait for the current file operation to finish"
            );
            let (root, current) = self.marked_folder_sources(*origin)?;
            ensure!(
                dialog.parent.as_deref() == Some(root.as_str()) && *hits == current,
                "The marked entries changed. Review the {} again.",
                kind.action()
            );
        }
        let path = dialog.destination()?;
        Ok(Some((dialog, path)))
    }

    pub(super) fn entry_dialog(
        &self,
        pane: u64,
        ssh: &SshOptions,
        named_profile: bool,
        export: &text_export::Export,
        references: PreviewReferences<'_>,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if let Some(review) = &self.copy_review {
            return Some(review.dialog(pane, self.generation, context));
        }
        if let Some(editor) = self.editor.as_ref().filter(|e| e.is_open()) {
            return Some(editor.dialog(pane, self.generation, context));
        }
        if let Some(recent) = &self.recent_copies {
            return Some(recent.dialog(recent_copies::connected(pane, self.generation), context));
        }
        if let Some(preview) = &self.preview {
            return Some(preview.dialog(pane, self, ssh, named_profile, references, context));
        }
        if let Some(space) = &self.folder_report {
            let progress = self
                .pending
                .as_ref()
                .and_then(|pending| pending.search_progress.as_ref())
                .map(|progress| progress.borrow().clone());
            return Some(space.dialog(
                pane,
                self.generation,
                progress.as_ref(),
                export,
                self.picking.is_some(),
                context,
            ));
        }
        let dialog = self.dialog.as_ref()?;
        let serial = dialog.serial;
        let generation = self.generation;
        if let Some(picker) = &dialog.destination_picker {
            return Some(picker.dialog(dialog, pane, generation, context));
        }
        if let EditAction::RenameMarked(review) = &dialog.action {
            return Some(review.dialog(dialog, pane, generation, ssh, context));
        }
        if let EditAction::UploadCopied(review) = &dialog.action {
            return Some(review.dialog(dialog, pane, generation, ssh, context));
        }
        if let EditAction::FolderBatch(FolderBatchKind::Delete, _, hits) = &dialog.action {
            let paths = hits
                .iter()
                .map(|hit| {
                    let kind = if hit.kind == Some(EntryKind::Directory) {
                        "Folder"
                    } else {
                        "File"
                    };
                    format!("{kind} · {}/{}", hit.parent.trim_end_matches('/'), hit.name)
                })
                .collect::<Vec<_>>()
                .join("\n");
            return Some(
                ContentDialog::new()
                    .title("Delete marked remote entries?")
                    .primary_button_text("Delete entries")
                    .close_button_text("Cancel")
                    .is_open(true)
                    .on_closed(context.callback(move |result| {
                        Message::Files(FileAction::FinishEdit(pane, generation, serial, result))
                    }))
                    .content(
                        StackPanel::new().spacing(8.0).min_width(300.0).children((
                            TextBlock::new()
                                .text(format!(
                                    "{} {} on {}@{}:{}",
                                    hits.len(),
                                    FolderBatchKind::Delete.subject(hits.len()),
                                    ssh.user,
                                    ssh.host,
                                    ssh.port
                                ))
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text("Deletion is permanent. Only empty folders can be deleted.")
                                .text_wrapping(TextWrapping::Wrap),
                            ScrollViewer::new()
                                .max_height(190.0)
                                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                                .content(
                                    TextBlock::new()
                                        .automation_id("sftp-delete-review-paths")
                                        .text(paths)
                                        .text_wrapping(TextWrapping::Wrap),
                                ),
                        )),
                    ),
            );
        }
        let mut valid = dialog.destination();
        if let EditAction::Delete(_, kind) = &dialog.action {
            let title = match kind {
                EntryKind::File => "Delete remote file?",
                EntryKind::Directory => "Delete remote folder?",
                EntryKind::Symlink => "Delete remote link?",
            };
            return Some(
                ContentDialog::new()
                    .title(title)
                    .primary_button_text("Delete")
                    .is_primary_button_enabled(valid.is_ok())
                    .close_button_text("Cancel")
                    .is_open(true)
                    .on_closed(context.callback(move |result| {
                        Message::Files(FileAction::FinishEdit(pane, generation, serial, result))
                    }))
                    .content(
                        StackPanel::new().spacing(8.0).min_width(300.0).children((
                            TextBlock::new()
                                .text(format!("{}@{}:{}", ssh.user, ssh.host, ssh.port))
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(valid.unwrap_or_else(|e| e.to_string()))
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ),
            );
        }
        let (title, label, confirm) = match dialog.action {
            EditAction::GoToFolder { .. } => ("Go to folder", "Remote folder path", "Open"),
            EditAction::CompareFolder { .. } => (
                "Compare SFTP folder",
                "Folder to compare",
                "Compare folders",
            ),
            EditAction::OpenFile { view, .. } => match view {
                DocumentView::File if view.is_image(&dialog.name) => {
                    ("Preview SFTP file", "Remote file path", "Preview image")
                }
                DocumentView::File => ("Preview SFTP file", "Remote file path", "Preview file"),
                DocumentView::Log => ("Open SFTP log", "Remote log path", "Open log"),
                DocumentView::Compare(_) => {
                    ("Compare SFTP file", "File to compare", "Compare files")
                }
            },
            EditAction::RestoreCopy(_) => (
                "Restore saved copy",
                "Destination folder",
                "Open restore draft",
            ),
            EditAction::Rename(_) | EditAction::RenameSearch(..) => {
                ("Rename entry", "New name", "Rename")
            }
            EditAction::Move(..) => ("Move remote entry", "Destination folder", "Move"),
            EditAction::Copy(_, CopyFileMode::ToFolder) => {
                ("Copy remote file", "Destination folder", "Copy")
            }
            EditAction::Copy(_, CopyFileMode::Duplicate) => {
                ("Duplicate remote file", "New name", "Duplicate")
            }
            EditAction::FolderBatch(FolderBatchKind::Move, ..) => {
                ("Move marked entries", "Destination folder", "Move")
            }
            EditAction::FolderBatch(FolderBatchKind::Copy, ..) => {
                ("Copy marked files", "Destination folder", "Copy")
            }
            EditAction::RenameMarked(_)
            | EditAction::UploadCopied(_)
            | EditAction::FolderBatch(FolderBatchKind::Rename | FolderBatchKind::Delete, ..) => {
                unreachable!()
            }
            EditAction::VerifyDownload(_) => (
                "Download and verify",
                "Expected SHA-256",
                "Choose destination",
            ),
            EditAction::Create => ("New folder", "Folder name", "Create"),
            EditAction::Delete(..) => unreachable!(),
        };
        let mut fields = vec![KeyedView::new(
            "name",
            TextBox::new()
                .automation_name(label)
                .placeholder_text(label)
                .text(&dialog.name)
                .on_text_changed(context.callback(move |name| {
                    Message::Files(FileAction::EditName(pane, generation, serial, name))
                })),
        )];
        if let EditAction::CompareFolder { expected, base, .. } = &dialog.action {
            if let Some(reference) = expected.upgrade() {
                let display = w11term::diagnostic_text::approval_text;
                let target = format!("{}@{}:{}", ssh.user, ssh.host, ssh.port);
                let hint = base.as_ref().map_or_else(
                    || "Enter an absolute folder path.".to_owned(),
                    |folder| format!("Enter an absolute path or a path relative to {folder}."),
                );
                fields.insert(
                    0,
                    KeyedView::new(
                        "folder-comparison-source",
                        TextBlock::new()
                            .text(format!(
                                "{}\nCompare on  {}\nCompare metadata including subfolders. {}",
                                display(&reference.label()),
                                display(&target),
                                display(&hint)
                            ))
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                );
            } else {
                valid = Err(anyhow!(
                    "The window folder reference changed. Reopen the comparison."
                ));
            }
        }
        if let EditAction::OpenFile {
            view, base, line, ..
        } = &dialog.action
        {
            let hint = base.as_ref().map_or_else(
                || {
                    match view {
                        DocumentView::Log => "Enter an absolute path, such as /var/log/syslog.",
                        DocumentView::File | DocumentView::Compare(_) => {
                            "Enter an absolute path, such as /etc/hosts."
                        }
                    }
                    .to_owned()
                },
                |folder| format!("Enter an absolute path or a path relative to {folder}"),
            );
            let source = match view.reference(references.text) {
                Ok(Some(reference)) => {
                    let display = w11term::diagnostic_text::approval_text;
                    let target = format!("{}@{}:{}", ssh.user, ssh.host, ssh.port);
                    format!(
                        "Reference  {}\nCompare on  {}\n{}",
                        display(&reference.label),
                        display(&target),
                        display(&hint)
                    )
                }
                Err(error) => {
                    valid = Err(error);
                    String::new()
                }
                Ok(None) => format!("{}@{}:{}\n{hint}", ssh.user, ssh.host, ssh.port),
            };
            fields.insert(
                0,
                KeyedView::new(
                    "document-source",
                    TextBlock::new()
                        .text(source)
                        .text_wrapping(TextWrapping::Wrap),
                ),
            );
            if !view.is_image(&dialog.name) && !matches!(view, DocumentView::Compare(_)) {
                fields.push(KeyedView::new(
                    "document-line",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(10.0)
                        .children((
                            TextBlock::new()
                                .text("Line number")
                                .vertical_alignment(VerticalAlignment::Center),
                            TextBox::new()
                                .width(164.0)
                                .automation_name("Open at line")
                                .placeholder_text(match view {
                                    DocumentView::Log => "Newest page",
                                    DocumentView::File | DocumentView::Compare(_) => "42 or 42:8",
                                })
                                .text(line)
                                .on_text_changed(context.callback(move |text| {
                                    Message::Files(FileAction::EditFileLine(
                                        pane, generation, serial, text,
                                    ))
                                })),
                        )),
                ));
                if let Some((_, number)) = dialog.suggested_location() {
                    let original = dialog.name.clone();
                    fields.push(KeyedView::new(
                        "document-location",
                        Button::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .style(ButtonStyle::Subtle)
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::UseSourceLocation(
                                    pane,
                                    generation,
                                    serial,
                                    original.clone(),
                                ))
                            }))
                            .content(format!("Use line {number}")),
                    ));
                }
            }
        }
        if let EditAction::RenameSearch(_, hit) = &dialog.action {
            fields.insert(
                0,
                KeyedView::new(
                    "rename-source",
                    TextBlock::new()
                        .automation_name("Remote rename source")
                        .text(format!(
                            "{}@{}:{} · {}/{}",
                            ssh.user,
                            ssh.host,
                            ssh.port,
                            hit.parent.trim_end_matches('/'),
                            hit.name
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ),
            );
        }
        if let EditAction::Move(target, _) | EditAction::Copy(target, _) = &dialog.action {
            let source_label = if matches!(dialog.action, EditAction::Copy(..)) {
                "Remote copy source"
            } else {
                "Remote move source"
            };
            fields.insert(
                0,
                KeyedView::new(
                    "folder-action-source",
                    TextBlock::new()
                        .automation_name(source_label)
                        .text(format!(
                            "{}@{}:{} · {}/{}",
                            ssh.user,
                            ssh.host,
                            ssh.port,
                            target.parent().trim_end_matches('/'),
                            target.name(),
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ),
            );
        } else if let EditAction::FolderBatch(kind, origin, hits) = &dialog.action {
            let subject = kind.subject(hits.len());
            let source = match origin {
                FolderBatchOrigin::Listing(_) => {
                    format!(" · {}", dialog.parent.as_deref().unwrap_or("/"))
                }
                FolderBatchOrigin::Search(_) => String::new(),
            };
            let paths = hits
                .iter()
                .map(|hit| match origin {
                    FolderBatchOrigin::Listing(_) => hit.name.clone(),
                    FolderBatchOrigin::Search(_) => {
                        format!("{}/{}", hit.parent.trim_end_matches('/'), hit.name)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            fields.insert(
                0,
                KeyedView::new(
                    "batch-sources",
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new()
                            .text(format!(
                                "{} {subject} on {}@{}:{}{source}",
                                hits.len(),
                                ssh.user,
                                ssh.host,
                                ssh.port
                            ))
                            .text_wrapping(TextWrapping::Wrap),
                        ScrollViewer::new()
                            .max_height(145.0)
                            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                            .content(
                                TextBlock::new()
                                    .text(paths)
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                    )),
                ),
            );
        }
        if dialog.action.uses_folder_picker() {
            fields.push(KeyedView::new(
                "browse-destination",
                Button::new()
                    .on_click(context.callback(move |_| {
                        Message::Files(FileAction::MoveDestination(
                            pane,
                            generation,
                            serial,
                            destination::Action::Show,
                        ))
                    }))
                    .content("Browse folders…"),
            ));
            if let Some(parent) = &dialog.parent {
                fields.push(KeyedView::new(
                    "destination-relative",
                    TextBlock::new()
                        .text(format!("Relative paths start in {parent}."))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
        }
        if let EditAction::VerifyDownload(target) = &dialog.action {
            fields.insert(
                0,
                KeyedView::new(
                    "download-source",
                    TextBlock::new()
                        .text(format!(
                            "{}@{}:{} · {}",
                            ssh.user,
                            ssh.host,
                            ssh.port,
                            target.name()
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ),
            );
            fields.push(KeyedView::new(
                "resume-download",
                CheckBox::new()
                    .automation_name("Resume interrupted download")
                    .is_checked(dialog.resume_download)
                    .on_is_checked_changed(context.callback(move |checked| {
                        Message::Files(FileAction::ResumeDownload(
                            pane, generation, serial, checked,
                        ))
                    }))
                    .content(TextBlock::new().text("Resume interrupted download")),
            ));
        }
        if !dialog.name.is_empty()
            && let Err(error) = &valid
        {
            fields.push(KeyedView::new(
                "error",
                TextBlock::new().text(error.to_string()),
            ));
        }
        Some(
            ContentDialog::new()
                .title(title)
                .primary_button_text(confirm)
                .is_primary_button_enabled(valid.is_ok())
                .close_button_text("Cancel")
                .is_open(true)
                .on_closed(context.callback(move |result| {
                    Message::Files(FileAction::FinishEdit(pane, generation, serial, result))
                }))
                .content(
                    StackPanel::new()
                        .spacing(8.0)
                        .min_width(300.0)
                        .keyed_children(fields),
                ),
        )
    }

    fn start_picker(&mut self) -> u64 {
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        self.picking = Some(self.dialog_serial);
        self.dialog_serial
    }

    fn finish_picker(&mut self, serial: u64) -> bool {
        if self.picking != Some(serial) {
            return false;
        }
        self.picking = None;
        self.open && self.dialog_serial == serial
    }

    fn close(&mut self) {
        self.open = false;
        self.command_visit = None;
        self.options_expanded = false;
        self.marked_downloads = None;
        self.close_search();
        self.saved_search = None;
        if self.preparing_drop.take().is_some() {
            self.status = "Cancelled before uploading any dropped items.".into();
        }
        self.bookmarks = None;
        self.cancel_entry_dialog();
        self.end_filter_edit();
        // Still await the native window's return, even if the drawer is reopened.
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
    }

    pub(super) fn awaiting_native_result(&self) -> bool {
        self.picking.is_some()
            || self.parsing
            || self.preparing_drop.is_some()
            || self.entry_dialog_open()
    }

    pub(super) fn bind_window(&mut self, sender: LocalSender<Message>) {
        self.end_filter_edit();
        self.cancel_entry_dialog();
        self.cached.get_mut().take();
        if let Some(pending) = &self.pending {
            *pending.destination.borrow_mut() = sender;
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.awaiting_native_result() || self.pending.is_some() || self.analysis_return.is_some()
    }

    pub(super) fn can_reveal_path(&self) -> bool {
        !self.busy() && !self.parsing && !self.entry_dialog_open()
    }

    fn transfer_file(&self) -> Option<&TransferFile> {
        match &self.pending.as_ref()?.step {
            Step::Transfer(file) => Some(file),
            _ => None,
        }
    }

    fn transfer_controls(&self, ctx: &ViewContext<TerminalApp>) -> Option<[View; 3]> {
        let transfer = self.pending.as_ref()?.transfer.as_ref()?;
        let id = transfer.id;
        let (bar, bytes) = transfer_progress_views(*transfer.progress.borrow());
        let cancel = Button::new()
            .is_enabled(!transfer.cancel.is_cancelled())
            .on_click(ctx.callback(move |_| Message::Files(FileAction::CancelTransfer(id))))
            .content("Cancel transfer");
        Some([bar, bytes, cancel])
    }

    pub(super) fn active_transfer(&self, generation: u64) -> Option<TransferView<'_>> {
        if self.generation != generation {
            return None;
        }
        if let Some(preparation) = &self.preparing_drop {
            return Some(TransferView {
                id: preparation.id,
                operation: TransferOperation::PrepareUpload,
                remote: self.directory.as_deref(),
                progress: None,
                batch: None,
                state: TransferPhase::Preparing,
            });
        }
        let file = self.transfer_file()?;
        let transfer = self.pending.as_ref()?.transfer.as_ref()?;
        let (operation, remote, _) = file.paths();
        Some(TransferView {
            id: transfer.id,
            operation,
            remote: Some(remote),
            progress: Some(*transfer.progress.borrow()),
            batch: (self.queue.total > 1).then(|| TransferBatchProgress {
                item: self.queue.next_item(),
                total: self.queue.total,
            }),
            state: if transfer.cancel.is_cancelled() {
                TransferPhase::Cancelling
            } else {
                TransferPhase::Running
            },
        })
    }

    fn transfer_stamp(&self) -> Option<(TransferId, bool)> {
        if let Some(preparation) = &self.preparing_drop {
            return Some((preparation.id, false));
        }
        let file = self.transfer_file()?;
        let active = self.pending.as_ref()?.transfer.as_ref()?;
        Some((active.id, file.is_download()))
    }

    fn cancel_transfer(&mut self, id: TransferId) -> Option<SftpCancelState> {
        if self
            .preparing_drop
            .as_ref()
            .is_some_and(|preparation| preparation.id == id)
        {
            self.preparing_drop = None;
            self.status = "Cancelled before uploading any dropped items.".into();
            self.cached.borrow_mut().take();
            return Some(SftpCancelState::CancelledBeforeStart);
        }
        let active = self.pending.as_ref()?.transfer.as_ref()?;
        if active.id != id {
            return None;
        }
        if active.cancel(id, &mut self.queue) {
            self.status = "Cancelling transfer…".into();
            self.cached.borrow_mut().take();
            Some(SftpCancelState::Cancelling)
        } else {
            Some(SftpCancelState::AlreadyCancelling)
        }
    }

    fn finish_transfer_queue(&mut self) {
        let finished = self.queue.finish(&mut self.status);
        if let Some(saved) = finished.saved {
            self.last_download = Some(saved);
        }
        if finished.details.is_some() {
            self.finished_transfer_details = finished.details;
        }
    }

    fn publish_ended_transfer(
        &mut self,
        session: &Session,
        previous: Option<(TransferId, bool)>,
        background: bool,
        outcome: TransferOutcome,
    ) {
        let details = self.finished_transfer_details.take();
        if let Some((id, download)) = previous
            && self
                .transfer_stamp()
                .is_none_or(|(current, _)| current != id)
        {
            let saved = self.last_download.as_ref().filter(|_| download).cloned();
            session.events.sftp_transfer_finished(
                id,
                outcome,
                &self.status,
                saved,
                details,
                background,
            );
        }
    }

    pub(super) fn observe_connection(&mut self, generation: u64) -> TransferOutcome {
        let mut outcome = TransferOutcome::Interrupted;
        if self.generation == generation {
            return outcome;
        }
        let mut last_download = self.last_download.take();
        let mut finished_transfer_details = None;
        let status = match self.pending.as_mut() {
            Some(Pending { step: Step::PinnedCopy(_), reply, .. }) => match reply.try_recv() {
                Ok(Ok(reply)) => format!("Copied {} before SSH reconnected.", w11term::diagnostic_text::approval_text(reply["path"].as_str().unwrap_or("file"))),
                Ok(Err(error)) => format!("Copy failed · {}", w11term::diagnostic_text::approval_text(&error)),
                Err(_) => "SSH reconnected during copy. Check the destination before retrying.".into(),
            },
            Some(Pending {
                step: Step::Change { change, .. },
                reply,
                ..
            }) => change_reconnect_status(change, reply),
            Some(Pending {
                step: Step::Permissions(..),
                reply,
                ..
            }) => match reply.try_recv() {
                Ok(Ok(_)) => "Server acknowledged the permission change before SSH reconnected. Reopen Properties to check the mode.".into(),
                Ok(Err(error)) => error,
                Err(_) => format!("SSH reconnected. {}.", w11term::sftp::PERMISSIONS_OUTCOME_UNKNOWN),
            },
            Some(Pending {
                step: Step::RenamePreflight(_),
                ..
            }) => "SSH reconnected while checking the rename. No entries were renamed.".into(),
            Some(Pending {
                step: Step::FolderBatch(batch),
                reply,
                ..
            }) => batch.reconnect_status(reply),
            Some(Pending {
                step: Step::Transfer(file),
                reply,
                transfer: Some(transfer),
                ..
            }) => {
                let (status, finished, terminal) =
                    file.reconnect_status(reply, transfer.progress.borrow().bytes, &mut self.queue);
                outcome = terminal;
                if finished.saved.is_some() {
                    last_download = finished.saved;
                }
                finished_transfer_details = finished.details;
                status
            }
            _ if self.move_listing_refresh.is_some() => format!(
                "{} before SSH reconnected. Refresh to browse.",
                self.move_listing_refresh.as_ref().unwrap().note,
            ),
            _ => match &self.reveal {
                Some(RevealTarget::Changed(change)) => format!(
                    "{} before SSH reconnected. Refresh to browse.",
                    change.completed()
                ),
                _ if self.preparing_drop.is_some() => {
                    "SSH reconnected before the dropped upload started.".into()
                }
                _ => "SSH connected. Refresh to browse.".into(),
            },
        };
        let editor = self.detach_editor();
        self.close_search();
        *self = Self {
            open: self.open,
            following: self.following,
            sort_order: self.sort_order,
            preserve_mtime: self.preserve_mtime,
            preserve_upload_times: self.preserve_upload_times,
            dialog_serial: self.dialog_serial,
            editor,
            last_download,
            finished_transfer_details,
            generation,
            status,
            ..Self::default()
        };
        outcome
    }

    fn observe_transfer_connection(&mut self, session: &Session, generation: u64, active: bool) {
        let previous = self.transfer_stamp();
        let outcome = self.observe_connection(generation);
        self.publish_ended_transfer(session, previous, !active || !self.open, outcome);
    }

    /// Sample only when ready to browse. A burst during a transfer or listing is
    /// coalesced into the latest report, without changing any transfer destination.
    fn follow_target(&mut self, report: &Option<Arc<str>>, host: &str) -> Option<String> {
        if !self.open
            || !self.following
            || self.busy()
            || self.filter_editing()
            || self.bookmarks.is_some()
            || self.search.is_some()
            || self.last_report == *report
        {
            return None;
        }
        self.last_report.clone_from(report);
        shell_directory(report.as_deref(), host)
            .filter(|path| Some(path) != self.directory.as_ref())
    }

    fn panel(
        &self,
        pane: u64,
        ssh: &SshOptions,
        profile: Option<&str>,
        viewport: DrawerViewport<'_>,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let DrawerViewport {
            shell_ready,
            profile_ready,
            layout,
            window_reference,
            window_folder_reference,
            pinned_file,
        } = viewport;
        if let Some(cached) = self.cached.borrow().as_ref().filter(|saved| {
            saved.profile.as_deref() == profile
                && saved.shell_ready == shell_ready
                && saved.profile_ready == profile_ready
                && saved.layout == layout
                && saved.window_reference.as_ref().map(Weak::as_ptr)
                    == window_reference.map(Arc::as_ptr)
                && saved.window_folder_reference.as_ref().map(Weak::as_ptr)
                    == window_folder_reference.map(Arc::as_ptr)
                && saved.pinned_file.as_ref().map(Weak::as_ptr) == pinned_file.map(Arc::as_ptr)
        }) {
            return cached.view.clone();
        }
        let cache = |view: View| {
            *self.cached.borrow_mut() = Some(CachedPanel {
                profile: profile.map(str::to_owned),
                shell_ready,
                profile_ready,
                layout,
                window_reference: window_reference.map(Arc::downgrade),
                window_folder_reference: window_folder_reference.map(Arc::downgrade),
                pinned_file: pinned_file.map(Arc::downgrade),
                view: view.clone(),
            });
            view
        };
        if let Some(search) = &self.search {
            return cache(search.view(self, pane, shell_ready, viewport, profile, context));
        }
        if let Some(list) = &self.bookmarks
            && Some(list.profile.as_str()) == profile
        {
            return cache(list.panel(self, pane, context));
        }
        use FileAction::*;
        let button = |label: &str, enabled: bool, action: FileAction| {
            Button::new()
                .is_enabled(enabled)
                .on_click(context.callback(move |_| Message::Files(action.clone())))
                .content(TextBlock::new().text(label))
        };
        let button_pair = |first: View, second: View| {
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((first, second))
        };
        let folder = self.directory.as_deref().unwrap_or(".");
        let generation = self.generation;
        let ready = !self.busy();
        let writable = ready && self.directory.is_some();
        let selected = self
            .page_entries()
            .find(|e| Some(&e.name) == self.selected.as_ref());
        let revision = self.listing_revision;
        let drop_target = DropTarget::new(pane, self, folder);
        let shell = if shell_ready {
            self.shell_origin(pane)
        } else {
            None
        };
        let listed = |entry: Option<&Entry>| ListedEntry {
            revision,
            parent: folder.into(),
            name: entry.map_or_else(String::new, |e| e.name.clone()),
            kind: entry.map_or(ListedKind::Missing, |e| e.kind),
        };
        let toolbar = self.listing_toolbar(
            pane,
            ssh,
            profile,
            selected.map(|entry| listed(Some(entry))),
            viewport,
            context,
        );
        let mut controls = Vec::new();
        controls.extend(self.reference_controls(pane, context));
        controls.extend(self.window_reference_status(pane, window_reference, context));
        if let Some(reference) = window_folder_reference {
            controls.push(
                TextBlock::new()
                    .automation_id("sftp-window-folder-reference")
                    .text(reference.label())
                    .text_wrapping(TextWrapping::Wrap)
                    .max_lines(3)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .into(),
            );
        }
        if let Some(reference) = &self.folder_reference {
            controls.push(
                TextBlock::new()
                    .automation_id("sftp-folder-reference")
                    .text(folder_report::archive::label(
                        reference.origin,
                        reference.saved_source.as_ref(),
                        &reference.root,
                        false,
                    ))
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }
        if let Some(saved) = &self.saved_search {
            controls.push(button(
                "Back to search results",
                writable && generation != 0,
                Search(pane, generation, find::Action::Restore(saved.serial)),
            ));
        }
        controls.push(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    self.sorting_control(pane, context),
                    Border::new().grid_column(1).content(
                        title_tools::button("Open shell here")
                            .is_enabled(shell.is_some())
                            .on_click(context.callback(move |_| {
                                directory_split::message(
                                    directory_split::Destination::Split(Axis::Columns),
                                    shell.as_ref(),
                                )
                            }))
                            .content(FontIcon::new().glyph("\u{e756}"))
                            .tooltip_with(title_tools::below("Open shell in this folder")),
                    ),
                )),
        );
        controls.push(self.listing_options(pane, context));
        controls.extend(self.resume_draft_button(pane, context));
        let filter_edit = move |edit| Message::Files(Filter(pane, generation, revision, edit));
        let filter: View = if let Some(input) = &self.filter_input {
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .children((
                    TextBox::new()
                        .element_ref(input)
                        .automation_name("Filter filenames")
                        .automation_id("sftp-filename-filter")
                        .placeholder_text("Filter filenames")
                        .text(&self.filter)
                        .on_text_changed(
                            context
                                .callback(move |text| filter_edit(FilenameFilterEdit::Query(text))),
                        ),
                    Border::new().grid_column(1).content(button(
                        "Done",
                        true,
                        EditFilter(pane, generation, revision, false),
                    )),
                ))
        } else {
            Button::new()
                .automation_name("Filter filenames…")
                .is_enabled(writable)
                .on_click(context.callback(move |_| {
                    Message::Files(EditFilter(pane, generation, revision, true))
                }))
                .content(TextBlock::new().text(if self.filter.is_empty() {
                    "Filter filenames…".into()
                } else {
                    let label = if self.filter_fuzzy {
                        "Fuzzy filter"
                    } else {
                        "Filter"
                    };
                    format!("{label}: {}", self.filter)
                }))
        };
        controls.push(
            Grid::new()
                .width(layout.content_width())
                .horizontal_alignment(HorizontalAlignment::Left)
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .children((
                    filter,
                    Border::new().grid_column(1).content(button(
                        "Clear filter",
                        writable && !self.filter.is_empty(),
                        ClearFilter(pane, generation, revision),
                    )),
                )),
        );
        if self.filter_editing() {
            controls.push(
                Grid::new()
                    .width(layout.content_width())
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        CheckBox::new()
                            .automation_name("Fuzzy filename filter")
                            .is_enabled(writable)
                            .is_checked(self.filter_fuzzy)
                            .on_is_checked_changed(context.callback(move |enabled| {
                                filter_edit(FilenameFilterEdit::Fuzzy(enabled))
                            }))
                            .content("Fuzzy search"),
                        command_palette::search_help_button(
                            "filename filter",
                            self.filter_show_help,
                            false,
                            context.callback(move |_| filter_edit(FilenameFilterEdit::ToggleHelp)),
                        ),
                    )),
            );
            if self.filter_show_help {
                controls.push(command_palette::search_guide(
                    112.0,
                    "Filename filter syntax",
                    [
                        "Check Fuzzy search to enable these operators.",
                        "rpt matches report by letters in order.",
                        "^build matches a name prefix. .log$ matches an extension.",
                        "!old excludes a term. log | txt accepts either term.",
                        r"Use \ to escape a space or operator. Turn off Fuzzy search to type a name literally.",
                    ],
                ));
            }
        }
        if let Some(marked) = &self.marked_downloads {
            let (can_add, hidden) = self.listing_mark_summary(marked);
            if hidden != 0 {
                let noun = if hidden == 1 { "mark" } else { "marks" };
                controls.push(
                    TextBlock::new()
                        .text(format!("{hidden} {noun} outside this filter"))
                        .into(),
                );
            }
            controls.push(
                StackPanel::new().spacing(6.0).children((
                    button_pair(
                        button(
                            "Mark all matches",
                            writable && can_add,
                            BulkListingMarks(
                                pane,
                                generation,
                                revision,
                                self.filter_revision,
                                SelectionChange::MarkAll,
                            ),
                        ),
                        button(
                            "Clear marks",
                            writable && !marked.is_empty(),
                            BulkListingMarks(
                                pane,
                                generation,
                                revision,
                                self.filter_revision,
                                SelectionChange::Clear,
                            ),
                        ),
                    ),
                    Button::new()
                        .automation_name("Download marked items")
                        .is_enabled(writable && !marked.is_empty())
                        .on_click(context.callback(move |_| {
                            Message::Files(Pick(
                                pane,
                                generation,
                                revision,
                                TransferPicker::DownloadMarked,
                            ))
                        }))
                        .content(
                            TextBlock::new().text(format!("Download marked ({})…", marked.len())),
                        ),
                    button(
                        "Move marked entries…",
                        writable && !marked.is_empty(),
                        StartFolderBatch(pane, generation, revision, FolderBatchKind::Move),
                    ),
                    button(
                        "Copy marked files…",
                        writable
                            && !marked.is_empty()
                            && self
                                .entries
                                .iter()
                                .filter(|entry| marked.contains(&entry.name))
                                .all(|entry| entry.kind == ListedKind::Known(EntryKind::File)),
                        StartFolderBatch(pane, generation, revision, FolderBatchKind::Copy),
                    ),
                    button(
                        "Rename marked entries…",
                        writable && generation != 0 && !marked.is_empty(),
                        StartFolderBatch(pane, generation, revision, FolderBatchKind::Rename),
                    ),
                    button(
                        "Delete marked entries…",
                        writable && generation != 0 && !marked.is_empty(),
                        StartFolderBatch(pane, generation, revision, FolderBatchKind::Delete),
                    ),
                    button(
                        "Exit selection",
                        writable,
                        SelectDownloads(pane, generation, revision, false),
                    ),
                )),
            );
        } else {
            controls.push(button(
                "Select entries…",
                writable,
                SelectDownloads(pane, generation, revision, true),
            ));
        }
        #[cfg(feature = "ui-smoke")]
        if let Some(file) = std::env::var_os("W11TERM_SFTP_DROP_SMOKE_ITEMS") {
            controls.push(button(
                "Drop fixture items",
                writable,
                SmokeDrop(drop_target.clone(), file.into()),
            ));
        }
        let count = self.matching_entries().len();
        if !self.filter.is_empty() {
            let label = match count {
                0 => "No matching files or folders".into(),
                1 => "1 match".into(),
                n => format!("{n} matches"),
            };
            controls.push(TextBlock::new().text(label).into());
        }
        if count > PAGE_SIZE {
            let pages = count.div_ceil(PAGE_SIZE);
            controls.push(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Previous",
                            ready && self.page > 0,
                            Page(pane, generation, revision, self.page.saturating_sub(1)),
                        ),
                        TextBlock::new().text(format!("{} / {pages}", self.page + 1)),
                        button(
                            "Next",
                            ready && self.page + 1 < pages,
                            Page(pane, generation, revision, self.page + 1),
                        ),
                    )),
            );
        }
        let details = listing::Details::for_listing(layout, self.marked_downloads.is_some());
        let list: Vec<_> = self
            .page_entries()
            .map(|entry| {
                let name = entry.name.clone();
                let label = if entry.kind == ListedKind::Known(EntryKind::Directory) {
                    format!("{name}/")
                } else {
                    name.clone()
                };
                let active = self.selected.as_ref() == Some(&name);
                let entry_action = Choose(pane, generation, listed(Some(entry)));
                let content = details.row(entry, &label);
                if let Some(marked) = &self.marked_downloads {
                    let entry_action = listed(Some(entry));
                    return KeyedView::new(
                        entry.name.as_str(),
                        CheckBox::new()
                            .automation_name(format!("Mark {label}"))
                            .is_enabled(ready && entry.can_mark_for_download())
                            .is_checked(marked.contains(&name))
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .on_is_checked_changed(context.callback(move |checked| {
                                Message::Files(MarkDownload(
                                    pane,
                                    generation,
                                    entry_action.clone(),
                                    checked,
                                ))
                            }))
                            .content(content),
                    );
                }
                KeyedView::new(
                    entry.name.as_str(),
                    Button::new()
                        .automation_name(label)
                        .is_enabled(ready)
                        .style(if active {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Subtle
                        })
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .padding(listing::Details::row_padding())
                        .on_click(context.callback(move |_| Message::Files(entry_action.clone())))
                        .content(content),
                )
            })
            .collect();
        let actions = ScrollViewer::new()
            .automation_name("SFTP actions")
            .max_height((layout.actions_max_height * 0.40).min(190.0))
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(
                StackPanel::new().spacing(6.0).keyed_children(
                    controls
                        .into_iter()
                        .enumerate()
                        .map(|(index, view)| KeyedView::new(index.to_string(), view)),
                ),
            );
        let mut activity = Vec::new();
        if let Some(transfer) = self.transfer_controls(context) {
            activity.extend(transfer);
        }
        activity.extend(self.stop_folder_batch_button(
            pane,
            FolderBatchOrigin::Listing(revision),
            context,
        ));
        if let Some(preparation) = &self.preparing_drop {
            activity.push(button(
                "Cancel transfer",
                true,
                CancelTransfer(preparation.id),
            ));
        }
        if let Some(Step::PinnedCopy(job)) = self.pending.as_ref().map(|p| &p.step) {
            activity.push(button(
                "Stop copy",
                !job.cancel.is_cancelled(),
                PinnedCopy(pane, generation, pinned_copy::Action::Stop(job.serial)),
            ));
        }
        // Another pane can clear or replace the window pin at any time.
        if let Some(label) = pinned_file.and_then(|source| source.label_for(pane)) {
            activity.push(
                TextBlock::new()
                    .text(label)
                    .max_width(layout.content_width())
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }
        if !self.status.is_empty() {
            activity.push(
                TextBlock::new()
                    .automation_id("sftp-listing-status")
                    .text(&self.status)
                    .max_width(layout.content_width())
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }
        if let Some(download) = &self.last_download {
            activity.push(button(
                explorer::download_label(download),
                ready,
                ShowSavedDownload(pane, download.clone()),
            ));
        }
        let feedback = (!activity.is_empty()).then(|| {
            KeyedView::new(
                "activity",
                ScrollViewer::new()
                    .automation_name("SFTP activity")
                    .max_height((layout.actions_max_height * 0.45).min(116.0))
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(
                        StackPanel::new().spacing(4.0).keyed_children(
                            activity
                                .into_iter()
                                .enumerate()
                                .map(|(index, view)| KeyedView::new(index.to_string(), view)),
                        ),
                    ),
            )
        });
        let footer = StackPanel::new()
            .spacing(6.0)
            .keyed_children(std::iter::once(KeyedView::new("actions", actions)).chain(feedback));
        let header = (count != 0).then(|| details.header()).flatten();
        let scroll = ScrollViewer::new()
            .grid_row(i32::from(header.is_some()))
            .automation_name("SFTP entries")
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(StackPanel::new().keyed_children(list));
        let entry_area = Grid::new().grid_row(1);
        let entry_area = if let Some(header) = header {
            entry_area
                .rows([GridLength::Auto, GridLength::STAR])
                .children((header, scroll))
        } else {
            entry_area.children((scroll,))
        };
        let panel = Border::new()
            .padding(PANEL_PADDING)
            .background(Color::rgb(31, 32, 35))
            .drop_policy(writable.then(|| {
                DragDropPolicy::new().storage_items(
                    DragDropAction::new(DragDropOperation::Copy)
                        .caption("Upload files and folders"),
                )
            }))
            .on_drop(context.callback(move |data| Message::Files(drop_target.data(data))))
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                    .row_spacing(6.0)
                    .children((
                        toolbar,
                        entry_area,
                        Border::new().grid_row(2).content(footer),
                    )),
            );
        cache(panel)
    }

    fn job(
        &mut self,
        id: u64,
        session: &Session,
        operation: Operation,
        step: Step,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let (tx, reply) = oneshot::channel();
        let reply = if let Step::SaveText(save) = &step
            && let Some(copy) = &save.deployment
        {
            vscode::deployment::record_on_success(reply, copy.clone())?
        } else {
            reply
        };
        let (tx_progress, transfer, search_progress) = match &step {
            Step::Transfer(_) => {
                let (tx, progress) = watch::channel(TransferProgress::default());
                let id = self.transfer_id(id);
                (
                    Some(JobProgress::Transfer(tx)),
                    Some(ActiveTransfer {
                        id,
                        cancel: TransferCancel::default(),
                        progress,
                    }),
                    None,
                )
            }
            Step::Search(..) | Step::FolderReport(_)
                if matches!(
                    &operation,
                    Operation::Find { .. }
                        | Operation::MeasureFolder { .. }
                        | Operation::InventoryFolder { .. }
                ) =>
            {
                let (tx, progress) = watch::channel(SearchProgress::default());
                (Some(JobProgress::Search(tx)), None, Some(progress))
            }
            _ => (None, None, None),
        };
        let pending = Pending::new(id, step, reply, transfer, search_progress, context)?;
        let step = &pending.step;
        let transfer = pending.transfer.as_ref();
        let cancel = match step {
            Step::Log(_) => self
                .preview
                .as_ref()
                .map(preview::EntryPreview::log_capture_cancel),
            Step::Preview(_) | Step::CompareReference(..) | Step::OpenLinkTarget(_) => {
                self.preview.as_ref().map(|p| p.cancel.clone())
            }
            Step::RefreshComparison(..) => self.comparison_cancel(),
            Step::RenamePreflight(batch) => batch.preflight_cancel(),
            Step::Search(..) => self.search.as_ref().and_then(|p| p.cancel.clone()),
            Step::FolderReport(_) | Step::CheckMissingFolders(_) | Step::RevealCompared(..) => self
                .folder_report
                .as_ref()
                .map(|panel| panel.cancel.clone()),
            Step::VerifyCompared(_) | Step::ReadComparedText(_) => {
                self.comparison_verification_cancel()
            }
            Step::MoveDestination(..) => self
                .dialog
                .as_ref()
                .and_then(|d| d.destination_picker.as_ref())
                .map(|p| p.cancel.clone()),
            _ => transfer.map(|active| active.cancel.clone()),
        };
        let deadline = tokio::time::Instant::now() + step.timeout(&operation, cancel.as_ref());
        session
            .input
            .send(Command::Sftp(Job {
                expected_generation: request_generation(&operation, self.generation),
                operation,
                progress: tx_progress,
                cancel,
                deadline,
                reply: tx,
            }))
            .map_err(|_| anyhow!("SSH session has closed"))?;
        if let Some(transfer) = transfer {
            session.events.sftp_transfer_started(transfer.id);
        }
        if matches!(step, Step::Transfer(file) if file.is_download()) && self.queue.completed == 0 {
            self.last_download = None;
        }
        self.pending = Some(pending);
        Ok(())
    }

    fn browse(
        &mut self,
        id: u64,
        session: &Session,
        path: String,
        direction: Option<HistoryDirection>,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        self.cancel_preview();
        self.close_search();
        self.bookmarks = None;
        self.opening_target = None;
        self.end_filter_edit();
        self.status = "Reading directory…".into();
        self.reveal = None;
        self.job(
            id,
            session,
            Operation::Realpath { path },
            Step::Canonical(direction),
            context,
        )
    }

    fn browse_document(
        &mut self,
        pane: u64,
        session: &Session,
        path: &str,
        request: Option<DocumentRequest>,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let (parent, name) = path.rsplit_once('/').context("Missing remote folder")?;
        let folder = if parent.is_empty() { "/" } else { parent };
        self.browse_named(
            pane,
            session,
            folder.into(),
            match request {
                None => format!("folder containing {path}"),
                Some(DocumentRequest::Preview(PreviewKind::Log(_))) => format!("log {path}"),
                Some(DocumentRequest::Preview(PreviewKind::Text(_) | PreviewKind::Image)) => {
                    format!("preview {path}")
                }
                Some(DocumentRequest::Compare(_)) => format!("comparison file {path}"),
                _ => bail!("Choose a text file, image or log to preview"),
            },
            None,
            context,
        )?;
        self.reveal = Some(match request {
            Some(request) => RevealTarget::Preview(name.to_owned(), request),
            None => RevealTarget::Existing(name.to_owned()),
        });
        Ok(())
    }

    fn browse_named(
        &mut self,
        pane: u64,
        session: &Session,
        path: String,
        description: String,
        direction: Option<HistoryDirection>,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        self.following = false;
        let result = self.browse(pane, session, path, direction, context);
        self.opening_target = Some(description);
        result
    }

    fn transfer_next(
        &mut self,
        id: u64,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let (op, transfer) = self
            .queue
            .remaining
            .pop_front()
            .context("No transfer selected")?;
        self.status = match &transfer {
            TransferFile::Upload { name, .. } => format!("Uploading {name}…"),
            TransferFile::UploadFolder { remote, .. } => format!("Uploading folder {remote}…"),
            TransferFile::Download { remote, .. } | TransferFile::DownloadFolder { remote, .. } => {
                format!(
                    "Downloading item {} of {}: {remote}…",
                    self.queue.next_item(),
                    self.queue.total
                )
            }
        };
        self.job(id, session, op, Step::Transfer(transfer), context)
    }

    fn tick(
        &mut self,
        id: u64,
        session: &Session,
        may_open_dialog: bool,
        context: &ComponentContext<TerminalApp>,
        outcome: &mut TransferOutcome,
    ) -> Result<()> {
        let Some(pending) = &mut self.pending else {
            return Ok(());
        };
        let result = match pending.reply.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => {
                if let Some(transfer) = pending.transfer.as_mut()
                    && transfer.progress.has_changed().unwrap_or(false)
                {
                    let _ = transfer.progress.borrow_and_update();
                    self.cached.borrow_mut().take();
                }
                if let Some(progress) = pending.search_progress.as_mut()
                    && progress.has_changed().unwrap_or(false)
                {
                    let _ = progress.borrow_and_update();
                    self.cached.borrow_mut().take();
                }
                return Ok(());
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                if let Step::Change { change, .. } = &pending.step {
                    Err(format!(
                        "SSH connection closed before {} started.",
                        change.description()
                    ))
                } else if let (Step::Transfer(file), Some(transfer)) =
                    (&pending.step, &pending.transfer)
                {
                    let error = file.interrupted(transfer.progress.borrow().bytes);
                    *outcome = TransferOutcome::Interrupted;
                    self.queue
                        .settle_item(file, TransferOutcome::Interrupted, None);
                    self.pending.take();
                    self.cached.borrow_mut().take();
                    bail!("{error}");
                } else if matches!(pending.step, Step::PinnedCopy(_)) {
                    Err("SSH connection closed. Check the destination before retrying.".into())
                } else {
                    Err("SSH connection closed".into())
                }
            }
            Ok(result) => result,
        };
        self.cached.borrow_mut().take();
        match (self.pending.take().unwrap().step, result) {
            (Step::Preview(serial), reply) => self.finish_preview(serial, reply),
            (Step::Log(serial), reply) => self.update_log(id, serial, reply, context),
            (Step::CompareReference(serial, reference), reply) => {
                self.finish_preview(serial, reply);
                if may_open_dialog {
                    self.compare_requested_reference(id, serial, reference, context);
                }
            }
            (Step::RefreshComparison(serial, attempt), reply) => {
                self.compare_refreshed_text(id, serial, attempt, reply, context);
            }
            (Step::FolderReport(serial), reply) => self.finish_folder_report(serial, reply),
            (Step::CheckMissingFolders(serial), reply) => self.finish_missing_check(serial, reply),
            (Step::CopyMissing(serial), reply) if self.folder_report.is_some() => {
                self.finish_missing_copy(id, session, serial, reply, context);
            }
            (Step::CopyMissing(_) | Step::PinnedCopy(_), reply) => {
                if let Some(path) = self.closed_copy_result(reply) {
                    self.job(
                        id,
                        session,
                        Operation::Ls { path: path.clone() },
                        Step::Listing(path, None),
                        context,
                    )?;
                }
            }
            (Step::RevealCompared(serial, revision), reply) => {
                self.parse_compared_listing(id, serial, revision, reply, context);
            }
            (Step::VerifyCompared(serial), reply) => {
                if let Some(operation) = self.finish_compared_verification(serial, reply) {
                    self.queue_compared_verification(id, session, serial, operation, context);
                }
            }
            (Step::ReadComparedText(serial), reply) => {
                self.prepare_compared_text(id, session, serial, reply, context);
            }
            (Step::OpenLinkTarget(serial), reply) => {
                self.finish_link_target(id, serial, reply, context)
            }
            (Step::Permissions(serial, mode), reply) => {
                self.finish_permissions(serial, mode, reply)
            }
            (Step::MoveDestination(serial, revision), reply) => {
                self.finish_destination_listing(serial, revision, reply)
            }
            (Step::RenamePreflight(batch), Ok(_)) => {
                self.start_folder_batch(id, session, batch, context)?;
            }
            (Step::RenamePreflight(_), Err(error)) => {
                self.status = format!("No entries were renamed. {error}");
            }
            (Step::FolderBatch(batch), reply) => {
                self.finish_folder_batch(id, session, batch, reply, context)?
            }
            (Step::Search(serial, note), reply) => {
                self.finish_search(serial, reply, note.as_deref())
            }
            (Step::RefreshText(request), result) => {
                self.finish_refresh(id, request, result, context);
            }
            (Step::OpenRecentCopy(request), result) => {
                self.finish_recent_copy(id, session, request, result, context);
            }
            (Step::CompareRecentCopy(request), result) => {
                self.finish_recent_live_comparison(id, request, result, context);
            }
            (Step::SaveText(save), result) => {
                if let Some((parent, name)) = self.finish_save(save, result) {
                    self.reveal = Some(RevealTarget::Existing(name));
                    if let Err(error) = self.job(
                        id,
                        session,
                        Operation::Ls {
                            path: parent.clone(),
                        },
                        Step::Listing(parent, None),
                        context,
                    ) {
                        self.reveal = None;
                        self.status
                            .push_str(&format!(". Refresh to list the new file: {error:#}"));
                    }
                }
            }
            (step, Err(error)) => {
                if let Step::Transfer(file) = &step {
                    self.queue.settle_item(file, TransferOutcome::Failed, None);
                }
                if let Step::IdentifyDelete(entry) = &step {
                    bail!("Could not delete {}: {error}", entry.name);
                }
                if let Step::Change { change, .. } = &step {
                    bail!("{}", change.error(&error));
                }
                if let Step::Transfer(TransferFile::Upload { name, .. }) = &step {
                    if !self.queue.overwrite_files
                        && self.entries.iter().any(|entry| &entry.name == name)
                    {
                        bail!("Upload of {name} failed (replacing files is off): {error}");
                    }
                    bail!("Upload of {name} failed: {error}");
                }
                if let Step::Transfer(TransferFile::DownloadFolder {
                    remote,
                    local,
                    selected,
                }) = &step
                {
                    bail!(
                        "Could not download {} to {}: {error}",
                        download_folder_subject(remote, *selected),
                        local.display()
                    );
                }
                if let Step::Transfer(TransferFile::Download { remote, .. }) = &step
                    && self.queue.batch_id.is_some()
                {
                    bail!("Could not download {remote}: {error}");
                }
                if let Step::Transfer(TransferFile::UploadFolder { remote, .. }) = &step {
                    bail!("Could not upload folder {remote}: {error}");
                }
                bail!("{error}");
            }
            (Step::IdentifyDelete(entry), Ok(reply)) => {
                if self.open && may_open_dialog {
                    self.confirm_identified(entry, &reply["attrs"])?;
                } else {
                    self.status.clear();
                }
            }
            (Step::Canonical(direction), Ok(reply)) => {
                let path = reply["entries"][0]["filename"]
                    .as_str()
                    .context("Missing canonical directory")?
                    .to_owned();
                ensure!(
                    !path.is_empty() && !path.contains('\0'),
                    "Invalid canonical directory"
                );
                if let Some(RevealTarget::CompareFolder {
                    path: requested, ..
                }) = &self.reveal
                {
                    check_comparison_directory(requested, &path)?;
                }
                if let Some(RevealTarget::UploadCopied(pending)) = &self.reveal {
                    pending.check_directory(&path)?;
                }
                self.job(
                    id,
                    session,
                    Operation::Ls { path: path.clone() },
                    Step::Listing(path, direction),
                    context,
                )?;
            }
            (Step::Listing(path, direction), Ok(reply)) => {
                let generation = self.generation;
                let order = self.sort_order;
                self.parsing = true;
                let rejected = Message::Files(FileAction::Listed(
                    id,
                    generation,
                    path.clone(),
                    direction,
                    Err("Unable to display the directory; refresh to retry".into()),
                ));
                context.spawn_background_with_rejection(
                    move |_| {
                        Message::Files(FileAction::Listed(
                            id,
                            generation,
                            path,
                            direction,
                            directory_entries(&reply, order).map_err(|e| e.to_string()),
                        ))
                    },
                    rejected,
                );
            }
            (Step::Transfer(file), Ok(reply)) => {
                self.status = file.outcome(&reply);
                if reply["cancelled"] == true {
                    *outcome = TransferOutcome::Cancelled;
                    self.queue
                        .settle_item(&file, TransferOutcome::Cancelled, Some(&reply));
                    self.finish_transfer_queue();
                    return Ok(());
                }
                let upload = !file.is_download();
                self.queue
                    .settle_item(&file, TransferOutcome::Completed, Some(&reply));
                if !upload && self.queue.batch_id.is_none() {
                    *outcome = TransferOutcome::Completed;
                    self.finish_transfer_queue();
                    return Ok(());
                }
                if self.queue.remaining.is_empty() {
                    *outcome = if self.queue.completed < self.queue.total {
                        TransferOutcome::Cancelled
                    } else {
                        TransferOutcome::Completed
                    };
                    self.finish_transfer_queue();
                    if upload {
                        let path = self.directory.clone().context("Missing upload directory")?;
                        if let Err(error) = self.job(
                            id,
                            session,
                            Operation::Ls { path: path.clone() },
                            Step::Listing(path, None),
                            context,
                        ) {
                            self.status
                                .push_str(&format!(" Directory refresh failed. {error:#}"));
                        }
                    }
                } else {
                    self.transfer_next(id, session, context)?;
                }
            }
            (
                Step::Change {
                    parent,
                    mut change,
                    search_origin,
                },
                Ok(reply),
            ) => {
                if let EntryChange::Move { directory, .. } | EntryChange::Copy { directory, .. } =
                    &mut change
                    && let Some(resolved) = reply["directory"].as_str()
                {
                    *directory = resolved.to_owned();
                }
                if let EntryChange::Copy { size, .. } = &mut change {
                    *size = reply["bytes_copied"].as_u64();
                }
                if let Some((serial, hit)) = search_origin {
                    return self.search_change_completed(id, session, serial, hit, change, context);
                }
                self.status = change.completed();
                if let EntryChange::Copy {
                    name,
                    directory,
                    size,
                } = &change
                {
                    self.accept_copied_entry(directory, name, *size);
                    return Ok(());
                }
                // The old name no longer identifies the entry the user selected.
                // If the follow-up listing fails, do not leave stale rows actionable.
                if matches!(
                    change,
                    EntryChange::Rename { .. } | EntryChange::Move { .. } | EntryChange::Delete(_)
                ) {
                    self.entries.clear();
                    self.matches.clear();
                    self.selected = None;
                    self.marked_downloads = None;
                    self.page = 0;
                }
                self.reveal = Some(RevealTarget::Changed(change));
                self.job(
                    id,
                    session,
                    Operation::Ls {
                        path: parent.clone(),
                    },
                    Step::Listing(parent, None),
                    context,
                )?;
            }
        }
        Ok(())
    }

    fn confirm_identified(&mut self, entry: ListedEntry, attrs: &Value) -> Result<()> {
        let ListedKind::Known(kind) = ListedKind::from_attrs(attrs) else {
            bail!(
                "Could not delete {}: the server did not identify a file, folder or link",
                entry.name
            );
        };
        self.begin_edit(
            entry.parent.clone(),
            EditAction::Delete(FileTarget::Listed(entry), kind),
        )?;
        self.status.clear();
        Ok(())
    }
}

impl LiveTab {
    pub(super) fn observe_file_connection(&mut self, generation: u64, active: bool) {
        self.files
            .observe_transfer_connection(&self.session, generation, active);
    }

    pub(super) fn follow_shell_directory(
        &mut self,
        frame: &w11term::terminal::Snapshot,
        context: &ComponentContext<TerminalApp>,
    ) {
        if !self.files.following || !self.files.open {
            return;
        }
        let Source::Ssh(ssh) = &self.source else {
            return;
        };
        self.files
            .observe_transfer_connection(&self.session, frame.connection_generation, true);
        if let Some(path) = self
            .files
            .follow_target(&frame.reported_directory, &ssh.host)
        {
            self.files.cached.borrow_mut().take();
            if let Err(error) =
                self.files
                    .browse(self.session.pane_id, &self.session, path, None, context)
            {
                self.files.status = format!("{error:#}");
            }
        }
    }
}

impl TerminalApp {
    pub(super) fn control_cancel_sftp_transfer(
        &mut self,
        transfer_id: TransferId,
    ) -> Result<Value> {
        let id = self
            .tab_for_pane(transfer_id.pane)
            .context("Unknown terminal pane")?;
        let active = self.tabs.active_id() == Some(id);
        let Some(Page::Terminal(tab)) = self.tabs.get_mut(id).map(|entry| &mut entry.page) else {
            bail!("Unknown terminal pane");
        };
        let generation = tab.session.frames.load().connection_generation;
        tab.observe_file_connection(generation, active);
        let previous = tab.files.transfer_stamp();
        let state = tab
            .files
            .cancel_transfer(transfer_id)
            .context("SFTP transfer is no longer active on that connection")?;
        tab.files.publish_ended_transfer(
            &tab.session,
            previous,
            !active || !tab.files.open,
            TransferOutcome::Cancelled,
        );
        Ok(serde_json::json!({ "transfer_id": transfer_id, "state": state }))
    }

    pub(super) fn browse_mounted_share(
        &mut self,
        authority: &Authority,
        path: &str,
        context: &ComponentContext<Self>,
    ) -> Result<()> {
        let pane = authority.pane;
        let id = self
            .tab_for_pane(pane)
            .context("The original SSH pane is closed")?;
        ensure!(
            self.folder_authority(pane).as_ref() == Some(authority),
            "The SSH connection has changed"
        );
        let active = self.tabs.active_id() == Some(id);
        let Some(AppTab {
            page: super::Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            bail!("The original SSH pane is closed");
        };
        let generation = tab.session.frames.load().connection_generation;
        ensure!(
            generation == authority.connection_generation(),
            "The SSH connection has changed"
        );
        tab.observe_file_connection(generation, active);
        let files = &mut tab.files;
        ensure!(
            !files.busy(),
            "The SFTP drawer is busy. Try again when the current operation finishes."
        );
        files.job(
            pane,
            &tab.session,
            Operation::ListMountedFolder { path: path.into() },
            Step::Listing(path.into(), None),
            context,
        )?;
        files.open = true;
        files.end_filter_edit();
        files.bookmarks = None;
        files.opening_target = None;
        files.following = false;
        files.reveal = None;
        files.directory = None;
        files.entries.clear();
        files.filter.clear();
        files.filter_fuzzy = false;
        files.matches.clear();
        files.selected = None;
        files.marked_downloads = None;
        files.page = 0;
        files.status = "Reading directory…".into();
        files.cached.borrow_mut().take();
        self.tabs.select(id);
        self.initial_grid.set(None);
        crate::input::clear_grid();
        self.sync_selection(context);
        self.activate(context);
        Ok(())
    }

    pub(super) fn sync_file_dialogs(&mut self) {
        self.resume_file_snapshot();
        let inactive = self
            .tabs
            .entries()
            .iter()
            .find_map(|entry| match &entry.value.page {
                Page::Terminal(tab)
                    if Some(entry.id) != self.tabs.active_id()
                        && (tab.files.entry_dialog_open()
                            || tab.files.identifying_delete()
                            || tab.files.filter_editing()) =>
                {
                    Some(entry.id)
                }
                _ => None,
            });
        if let Some(id) = inactive
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(id)
        {
            tab.files.cancel_entry_dialog();
            tab.files.end_filter_edit();
        }
    }

    fn resume_file_snapshot(&mut self) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let available = self.can_open_window_dialog();
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        {
            tab.files.resume_analysis_snapshot(
                tab.session.frames.load().connection_generation,
                available,
            );
        }
    }

    pub(super) fn drawer_shell_eligible(&self, tab: &LiveTab, generation: u64) -> bool {
        tab.session.is_direct_ssh_shell()
            && tab.session.frames.load().connection_generation == generation
            && !self.outgoing.as_ref().is_some_and(|transfer| {
                self.tabs
                    .active_group_id()
                    .is_some_and(|group| transfer.includes_group(group))
            })
    }

    pub(super) fn with_file_drawer(&self, content: View, context: &mut ViewContext<Self>) -> View {
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
        else {
            return content;
        };
        let Source::Ssh(ssh) = &tab.source else {
            return content;
        };
        if !tab.files.open {
            return content;
        }
        let connection = tab.session.ssh_connection_at(tab.files.generation);
        let bookmark_profile = tab.profile_name.as_deref().filter(|name| {
            self.catalog.profiles.get(*name).is_some_and(|saved| {
                connection.as_ref().is_some_and(|link| {
                    w11term::profiles::BookmarkPeer::connection_matches_profile(link, saved)
                })
            })
        });
        let shell_ready =
            connection.is_some() && self.drawer_shell_eligible(tab, tab.files.generation);
        let profile_ready = shell_ready
            && self.can_use_profile_catalog()
            && self.ssh_folder_profile(tab, tab.files.generation).is_some();
        let layout = DrawerLayout::for_window(self.workspace_width(), self.window_height);
        tab.files.publish_search_focus(tab.session.pane_id, context);
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Pixel(layout.width)])
            .keyed_children([
                KeyedView::new("terminal", Border::new().grid_column(0).content(content)),
                KeyedView::new(
                    "files",
                    Border::new()
                        .automation_id(format!("w11term-sftp-{}", tab.session.pane_id))
                        .grid_column(1)
                        .content(tab.files.panel(
                            tab.session.pane_id,
                            ssh,
                            bookmark_profile,
                            DrawerViewport {
                                shell_ready,
                                profile_ready,
                                layout,
                                window_reference: self.window_file_reference.as_ref(),
                                window_folder_reference: self.window_folder_reference.as_ref(),
                                pinned_file: self.current_file_pin(),
                            },
                            context,
                        )),
                ),
            ])
    }

    fn selected_document_location(
        &self,
        id: TabId,
        generation: u64,
        view: DocumentView,
    ) -> Option<(String, String)> {
        let super::Page::Terminal(tab) = &self.tabs.get(id)?.page else {
            return None;
        };
        let Source::Ssh(ssh) = &tab.source else {
            return None;
        };
        let frame = tab.session.frames.load();
        if frame.connection_generation != generation {
            return None;
        }
        let text = self
            .terminal_selection(tab, &frame)?
            .visible_logical_line(&frame, 4096)?;
        let (path, position) = w11term::hints::selected_file_position(&text)?;
        if path.starts_with('~') || path.contains(':') {
            return None;
        }
        // Relative terminal output belongs to the shell, even if Files is browsing elsewhere.
        let cwd = shell_directory(frame.reported_directory.as_deref(), &ssh.host);
        Some((
            document_path(path, cwd.as_deref()).ok()?,
            position
                .map(|p| view.editable_position(p).to_string())
                .unwrap_or_default(),
        ))
    }

    pub(super) fn file_action(&mut self, action: FileAction, context: &ComponentContext<Self>) {
        use FileAction::*;
        let pane = match &action {
            CancelTransfer(target) => target.pane,
            Drop(target, ..) | PreparedDrop(target, ..) | UploadCopied(target) => target.pane,
            #[cfg(feature = "ui-smoke")]
            SmokeDrop(target, ..) => target.pane,
            Toggle | OpenHere => match self.tabs.active().and_then(AppTab::pane_id) {
                Some(id) => id,
                None => return,
            },
            ShowTransfer(id)
            | ShowSavedDownload(id, _)
            | Close(id)
            | Bookmarks(id, ..)
            | OpenSftpFolder(id, ..)
            | OpenFilePath(id, ..)
            | UploadCopiedHere(id, ..)
            | CompareFolderPath(id, ..)
            | OpenSavedSftpCopies(id, ..)
            | RunSavedSftpSearch(id, ..)
            | ResetDefaultFolder(id, ..)
            | OpenDefaultFolder(id, ..)
            | Search(id, ..)
            | FocusSearch(id, ..)
            | Follow(id, ..)
            | Reveal(id, ..)
            | RevealPreview(id, ..)
            | Browse(id, ..)
            | History(id, ..)
            | GoToFolder(id, ..)
            | ShowFolderReport(id, ..)
            | FolderReport(id, ..)
            | LocalFolderCaptured(id, ..)
            | ComparedEntryListed(id, ..)
            | ClearFolderReference(id, ..)
            | CheckDeployment(id, ..)
            | FolderReferenceArchive(id, ..)
            | WindowFolderReference(id, ..)
            | PinnedCopy(id, ..)
            | OpenEntry(id, ..)
            | EditFilter(id, ..)
            | FocusFilter(id, ..)
            | Filter(id, ..)
            | ClearFilter(id, ..)
            | Sort(id, ..)
            | Choose(id, ..)
            | SelectDownloads(id, ..)
            | MarkDownload(id, ..)
            | BulkListingMarks(id, ..)
            | CopyPath(id, ..)
            | CopyMarkedArguments(id, ..)
            | AppendPaths(id, ..)
            | Preview(id, ..)
            | RefreshTail(id, ..)
            | BytePreview(id, ..)
            | BytePinEdit(id, ..)
            | SetTailFollow(id, ..)
            | SetTailLocalTimestamps(id, ..)
            | PollTail(id, ..)
            | Log(id, ..)
            | Markdown(id, ..)
            | ClosePreview(id, ..)
            | SavePreviewSnapshot(id, ..)
            | PreviewSnapshotSaved(id, ..)
            | OpenLinkTarget(id, ..)
            | LinkTargetListed(id, ..)
            | ShowFullPreview(id, ..)
            | MovePreviewMatch(id, ..)
            | FindInPreview(id, ..)
            | CopySourceLocation(id, ..)
            | PinSourceLocation(id, ..)
            | CopyChecksum(id, ..)
            | VerifyChecksum(id, ..)
            | ComparisonReady(id, ..)
            | DismissComparison(id, ..)
            | DraftComparison(id, ..)
            | ComparisonSource(id, ..)
            | RefreshComparison(id, ..)
            | ReviewComparison(id, ..)
            | PreviewComparisonExport(id, ..)
            | TextReference(id, ..)
            | UseDotfilePreview(id, ..)
            | ReviewPreview(id, ..)
            | Permissions(id, ..)
            | StartTextEditor(id, ..)
            | RecentCopies(id, ..)
            | ResumeTextEditor(id, ..)
            | TextEditor(id, ..)
            | EditorWorkReady(id, ..)
            | Rename(id, ..)
            | RenameMarkedText(id, ..)
            | ConfirmRenameMarked(id, ..)
            | MoveEntry(id, ..)
            | CopyEntry(id, ..)
            | StartFolderBatch(id, ..)
            | StopFolderBatch(id, ..)
            | MoveDestination(id, ..)
            | VerifyDownload(id, ..)
            | Delete(id, ..)
            | NewFolder(id, ..)
            | NewTextFile(id, ..)
            | EditName(id, ..)
            | EditFileLine(id, ..)
            | UseSourceLocation(id, ..)
            | ResumeDownload(id, ..)
            | FinishEdit(id, ..)
            | Page(id, ..)
            | OptionsExpanded(id, ..)
            | Replace(id, ..)
            | PreserveMtime(id, ..)
            | AtomicUploads(id, ..)
            | PreserveUploadTimes(id, ..)
            | Pick(id, ..)
            | Picked(id, ..)
            | Listed(id, ..)
            | Tick(id) => *id,
        };
        let Some(id) = self.tab_for_pane(pane) else {
            return;
        };
        if matches!(&action, PinnedCopy(..)) && self.current_file_pin().is_none() {
            self.pinned_file = None;
        }
        let visible = self.tabs.active_id() == Some(id);
        let covered = self
            .active_drawer()
            .is_some_and(|drawer| drawer != super::ActiveDrawer::Files);
        let review_busy = matches!(&action, Log(_, _, _, log_document::Action::ReviewEntry(..)))
            && self.openrouter_busy();
        let review_generation = match &action {
            ReviewPreview(_, generation, ..)
            | FolderReport(_, generation, _, folder_report::Action::Analyze(..)) => {
                Some(*generation)
            }
            _ => None,
        };
        let text_available = review_generation.is_some() && self.analysis_available();
        let file_question = review_generation
            .filter(|_| text_available)
            .and_then(|generation| self.file_question(Some((pane, generation))));
        let selected_document = match &action {
            OpenFilePath(_, generation, view @ (DocumentView::File | DocumentView::Log))
                if visible =>
            {
                self.selected_document_location(id, *generation, *view)
            }
            _ => None,
        };
        let transferring = self.outgoing.as_ref().is_some_and(|transfer| {
            self.tabs
                .group_id(id)
                .is_some_and(|group| transfer.includes_group(group))
        });
        let Some(AppTab {
            page: super::Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let Source::Ssh(ssh) = &tab.source else {
            return;
        };
        if visible
            && covered
            && matches!(
                action,
                Toggle
                    | OpenHere
                    | ShowTransfer(_)
                    | OpenSftpFolder(..)
                    | OpenFilePath(..)
                    | UploadCopiedHere(..)
                    | CompareFolderPath(..)
                    | Reveal(..)
                    | RevealPreview(..)
                    | OpenSavedSftpCopies(..)
                    | RunSavedSftpSearch(..)
            )
        {
            self.command_reference.close();
            self.health.close(&mut self.diagnostic_control);
            self.diagnostics_open = false;
            self.triage.set_open(false);
            self.packet_capture.set_open(false);
            self.flame_graph.divider.cancel();
            self.flame_graph.open = false;
            if matches!(action, Toggle) && tab.files.open {
                return;
            }
        }
        let session = &tab.session;
        let files = &mut tab.files;
        let transfer_profile = |generation| {
            let name = tab.profile_name.as_deref()?;
            let connection = session.ssh_connection_at(generation)?;
            Some((name, BookmarkPeer::from_connection(&connection)))
        };
        let frame = session.frames.load();
        let may_open_dialog = visible
            && !transferring
            && frame.prompt.is_none()
            && session.prompts.current().is_none()
            && self.title_editor.is_none()
            && self.picker.is_none()
            && self.switcher.is_none()
            && !self.clipboard.is_open();
        let dialog_was_open = files.entry_dialog_open();
        let drawer_was_open = files.open;
        let drop_allowed = may_open_dialog
            || (!visible
                && !transferring
                && frame.prompt.is_none()
                && session.prompts.current().is_none());
        let was_editing = files.filter_editing();
        let search_before = files.keyboard_search(pane);
        let finish_filter =
            may_open_dialog && was_editing && matches!(action, EditFilter(_, _, _, false));
        files.observe_transfer_connection(session, frame.connection_generation, visible);
        if !matches!(
            action,
            Tick(_)
                | Picked(..)
                | ComparisonReady(..)
                | PreviewComparisonExport(_, _, _, preview::ExportAction::Finished(..))
                | EditorWorkReady(..)
                | PreviewSnapshotSaved(..)
                | FolderReferenceArchive(_, _, folder_report::archive::Action::Finished(..))
                | FolderReport(
                    _,
                    _,
                    _,
                    folder_report::Action::Text(
                        folder_report::text::Action::Prepared(..)
                            | folder_report::text::Action::Exported(..)
                    )
                )
                | RecentCopies(
                    _,
                    _,
                    recent_copies::Action::Listed(..)
                        | recent_copies::Action::LocalReady(..)
                        | recent_copies::Action::SshReviewReady(..)
                )
                | Markdown(_, _, _, markdown::Action::Parsed(..))
                | Log(
                    _,
                    _,
                    _,
                    log_document::Action::Loaded(_)
                        | log_document::Action::Read(..)
                        | log_document::Action::Jumped(_)
                        | log_document::Action::ExportFinished(_)
                        | log_document::Action::MatchResultsReady(_)
                )
                | Listed(..)
                | LinkTargetListed(..)
                | Drop(..)
                | PreparedDrop(..)
                | CancelTransfer(_)
        ) && !visible
        {
            return;
        }
        if matches!(&action, Preview(_, g, ..) | ClosePreview(_, g, ..) | OpenLinkTarget(_, g, ..) | LinkTargetListed(_, g, ..) | ShowFullPreview(_, g, ..) | MovePreviewMatch(_, g, ..) | FindInPreview(_, g, ..) | CopyChecksum(_, g, ..) | VerifyChecksum(_, g, ..) | ComparisonReady(_, g, ..) | Permissions(_, g, ..) | NewFolder(_, g, ..) | NewTextFile(_, g, ..) | Choose(_, g, ..) | SelectDownloads(_, g, ..) | MarkDownload(_, g, ..) | BulkListingMarks(_, g, ..) | Rename(_, g, ..) | RenameMarkedText(_, g, ..) | ConfirmRenameMarked(_, g, ..) | MoveEntry(_, g, ..) | CopyEntry(_, g, ..) | StartFolderBatch(_, g, ..) | StopFolderBatch(_, g, ..) | MoveDestination(_, g, ..) | VerifyDownload(_, g, ..) | Delete(_, g, ..) | EditName(_, g, ..) | ResumeDownload(_, g, ..) | FinishEdit(_, g, ..) | Follow(_, g, ..) | Reveal(_, g, ..) | RevealPreview(_, g, ..) | Browse(_, g, ..) | GoToFolder(_, g, ..) | ShowFolderReport(_, g, ..) | FolderReport(_, g, ..) | OpenEntry(_, g, ..) | Replace(_, g, ..) | PreserveMtime(_, g, ..) | AtomicUploads(_, g, ..) | PreserveUploadTimes(_, g, ..) | Pick(_, g, ..) | Picked(_, g, ..) | Listed(_, g, ..) | Filter(_, g, ..) | ClearFilter(_, g, ..) | FocusFilter(_, g, ..) | EditFilter(_, g, ..) | Page(_, g, ..) | Sort(_, g, ..) if *g != files.generation)
        {
            if visible
                && (dialog_was_open != files.entry_dialog_open()
                    || was_editing != files.filter_editing()
                    || search_before != files.keyboard_search(pane))
            {
                self.connection_ui(id);
            }
            return;
        }
        if matches!(&action, Browse(_, _, r, _) | Filter(_, _, r, _) | ClearFilter(_, _, r) | FocusFilter(_, _, r, _) | EditFilter(_, _, r, _) | Page(_, _, r, _) | Sort(_, _, r, _) | SelectDownloads(_, _, r, _) | BulkListingMarks(_, _, r, ..) if *r != files.listing_revision)
        {
            return;
        }
        if let Sort(_, _, _, order) = &action
            && (!may_open_dialog
                || !files.open
                || files.directory.is_none()
                || files.bookmarks.is_some()
                || files.busy()
                || *order == files.sort_order)
        {
            return;
        }
        if let OptionsExpanded(_, generation, expanded) = &action
            && (!files.open
                || *generation != files.generation
                || *expanded == files.options_expanded)
        {
            return;
        }
        let editor_typing = matches!(
            &action,
            TextEditor(_, _, editor::Action::Text(_) | editor::Action::Name(_))
        );
        let previous_transfer = if matches!(
            action,
            Tick(_) | Toggle | Close(_) | CancelTransfer(_) | PreparedDrop(..)
        ) {
            files.transfer_stamp()
        } else {
            None
        };
        let keep_directory = editor_typing
            || matches!(
                &action,
                Filter(..)
                    | ClearFilter(..)
                    | FocusFilter(..)
                    | FocusSearch(..)
                    | Sort(..)
                    | AppendPaths(..)
                    | OptionsExpanded(..)
                    | Log(..)
                    | SetTailLocalTimestamps(..)
                    | BytePreview(..)
                    | BytePinEdit(..)
                    | Markdown(..)
                    | ShowTransfer(..)
            );
        if !editor_typing
            && !matches!(
                action,
                Tick(_)
                    | PollTail(..)
                    | Log(_, _, _, log_document::Action::Poll)
                    | EditName(..)
                    | EditFileLine(..)
                    | UseSourceLocation(..)
                    | FocusFilter(..)
                    | FocusSearch(..)
                    | OpenDefaultFolder(..)
            )
        {
            files.cached.borrow_mut().take();
        }
        let mut outcome = TransferOutcome::Failed;
        let mut dotfile_excerpt = None;
        let mut draft_paths = None;
        let mut text_review = None;
        let mut log_export = None;
        let mut log_review = None;
        let mut live_check = None;
        let result = (|| -> Result<()> {
            match action {
                Search(_, generation, action)
                    if files.open && may_open_dialog && generation == files.generation =>
                {
                    files.filename_search(
                        pane,
                        session,
                        action,
                        tab.profile_name.as_deref().map(|name| (name, &self.store)),
                        context,
                    )?;
                }
                Search(..) => {}
                FocusSearch(_, generation, serial, attempt) if generation == files.generation => {
                    files.focus_search_query(pane, serial, attempt, may_open_dialog, context);
                }
                FocusSearch(..) => {}
                Bookmarks(_, generation, action)
                    if files.open && generation == files.generation =>
                {
                    files.bookmark_action(
                        pane,
                        action,
                        tab.profile_name.as_deref(),
                        &self.store,
                        session,
                        context,
                    )?;
                }
                Bookmarks(..) => {}
                OpenSftpFolder(_, generation, source, path, opening)
                    if may_open_dialog
                        && generation == files.generation
                        && files.can_reveal_path() =>
                {
                    files.open = true;
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                    let label = match source {
                        FolderSource::PinnedFile(profile, expected) => {
                            let (current, peer) = transfer_profile(generation)
                                .context("The SSH connection has changed")?;
                            ensure!(current == profile, "The active SSH profile changed");
                            let pins = self.store.sftp_pins(&profile, &peer, expected.list())?;
                            ensure!(
                                pins.get(&path) == Some(&expected),
                                "The pinned location changed. Reopen the file picker."
                            );
                            if let PickerOpen::Resume(last) = opening {
                                ensure!(
                                    matches!(expected, w11term::profiles::SftpFilePin::Text { .. })
                                        && files.history.recent_preview(&path)
                                            == Some(PreviewKind::Text(Some(last))),
                                    "The recent position changed. Reopen the file picker."
                                );
                            }
                            let request = opening.request(|start| match expected {
                                w11term::profiles::SftpFilePin::Log {} => PreviewKind::Log(start),
                                w11term::profiles::SftpFilePin::Image {} => PreviewKind::Image,
                                w11term::profiles::SftpFilePin::Text { line, column } => {
                                    PreviewKind::Text(
                                        line.map(|line| SourcePosition { line, column }),
                                    )
                                }
                            });
                            return files.browse_document(pane, session, &path, request, context);
                        }
                        FolderSource::RecentFile(_) => {
                            let kind = files
                                .history
                                .recent_preview(&path)
                                .context("The file is no longer in this connection's history")?;
                            return files.browse_document(
                                pane,
                                session,
                                &path,
                                opening.request(|_| kind),
                                context,
                            );
                        }
                        FolderSource::RecentLog(_) => {
                            ensure!(
                                files.history.recent_logs().any(|recent| recent == path),
                                "The log is no longer in this connection's history"
                            );
                            return files.browse_document(
                                pane,
                                session,
                                &path,
                                opening.request(PreviewKind::Log),
                                context,
                            );
                        }
                        FolderSource::Bookmark(profile) => {
                            let (current, peer) = transfer_profile(generation)
                                .context("The SSH connection has changed")?;
                            ensure!(current == profile, "The active SSH profile changed");
                            files.check_bookmark(&self.store, &profile, &peer, &path)?;
                            "bookmark"
                        }
                        FolderSource::Visited { .. } => {
                            ensure!(
                                files.history.visited().any(|visited| visited == path),
                                "The folder is no longer in this connection's history"
                            );
                            "folder"
                        }
                    };
                    let description = format!("{label} {path}");
                    files.browse_named(pane, session, path, description, None, context)?;
                }
                OpenSftpFolder(..) => {}
                opening
                @ (OpenFilePath(_, generation, _) | CompareFolderPath(_, generation, _))
                    if may_open_dialog
                        && generation == files.generation
                        && files.can_reveal_path() =>
                {
                    let base = files
                        .directory
                        .clone()
                        .filter(|path| files.open && path.starts_with('/'))
                        .or_else(|| {
                            shell_directory(frame.reported_directory.as_deref(), &ssh.host)
                        });
                    let revision = files.listing_revision;
                    let (name, edit) = match opening {
                        CompareFolderPath(_, _, id) => {
                            let Some(reference) =
                                self.window_folder_reference.as_ref().filter(|r| r.id == id)
                            else {
                                return Ok(());
                            };
                            (
                                reference.root().to_owned(),
                                EditAction::CompareFolder {
                                    revision,
                                    expected: Arc::downgrade(reference),
                                    base,
                                },
                            )
                        }
                        OpenFilePath(_, _, view) => {
                            let (name, line) =
                                match view.reference(self.window_file_reference.as_ref())? {
                                    Some(reference) => (reference.path.clone(), String::new()),
                                    None => selected_document.unwrap_or_default(),
                                };
                            (
                                name,
                                EditAction::OpenFile {
                                    view,
                                    revision,
                                    base,
                                    line,
                                },
                            )
                        }
                        _ => unreachable!(),
                    };
                    files.show_entry_dialog(files.directory.clone(), edit);
                    if let Some(dialog) = &mut files.dialog {
                        dialog.name = name;
                    }
                }
                OpenFilePath(..) | CompareFolderPath(..) => {}
                OpenSavedSftpCopies(_, generation)
                    if may_open_dialog
                        && generation == files.generation
                        && files.can_show_recent_copies() =>
                {
                    files.open = true;
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                    files.recent_copies_action(
                        pane,
                        recent_copies::Action::Show,
                        session,
                        context,
                    )?;
                }
                OpenSavedSftpCopies(..) => {}
                RunSavedSftpSearch(_, generation, choice)
                    if may_open_dialog
                        && generation == files.generation
                        && files.can_reveal_path() =>
                {
                    let (profile, peer) = transfer_profile(generation)
                        .context("The SSH connection or saved profile changed")?;
                    files.open = true;
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                    let search = choice.verify(&self.store, profile, &peer)?;
                    files.run_picker_search(pane, session, search, context);
                }
                RunSavedSftpSearch(..) => {}
                ResetDefaultFolder(_, generation, kind)
                | OpenDefaultFolder(_, generation, kind)
                    if files.open
                        && may_open_dialog
                        && !files.busy()
                        && generation == files.generation =>
                {
                    let (name, peer) = transfer_profile(generation)
                        .context("Choose a connected, saved SSH profile")?;
                    if matches!(action, ResetDefaultFolder(..)) {
                        self.store.set_sftp_start_folder(name, &peer, kind, None)?;
                        let transfers = match kind {
                            SftpStartFolder::Upload => "Uploads",
                            SftpStartFolder::Download => "Downloads",
                        };
                        files.status = format!(
                            "{transfers} will use the Windows dialog's usual starting folder."
                        );
                    } else {
                        let direction = kind.direction();
                        let folder = self
                            .store
                            .sftp_start_folder(name, &peer, kind)?
                            .with_context(|| {
                                format!("No default {direction} folder is set for {name}.")
                            })?;
                        explorer::open_location(explorer::Location::Drive(folder), context);
                    }
                }
                ResetDefaultFolder(..) | OpenDefaultFolder(..) => {}
                Toggle => {
                    if files.open {
                        files.close();
                        outcome = TransferOutcome::Cancelled;
                    } else {
                        files.open = true;
                    }
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                    if files.open && files.directory.is_none() && !files.busy() {
                        files.browse(pane, session, ".".into(), None, context)?;
                    }
                }
                ShowTransfer(_) => {
                    files.open = true;
                    files.bookmarks = None;
                    files.close_search();
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                }
                ShowSavedDownload(_, saved) => {
                    if may_open_dialog
                        && files.open
                        && !files.busy()
                        && files.last_download.as_ref() == Some(&saved)
                    {
                        explorer::show_download(saved, context);
                    }
                }
                OpenHere => {
                    files.bookmarks = None;
                    files.open = true;
                    self.initial_grid.set(None);
                    crate::input::clear_grid();
                    if !files.busy() {
                        let path = shell_directory(frame.reported_directory.as_deref(), &ssh.host)
                            .unwrap_or_else(|| ".".into());
                        files.browse(pane, session, path, None, context)?;
                    }
                }
                Close(_) => {
                    files.close();
                    outcome = TransferOutcome::Cancelled;
                }
                ClosePreview(_, _, serial) => files.close_preview(serial),
                SavePreviewSnapshot(_, generation, serial) => {
                    if generation == files.generation
                        && may_open_dialog
                        && let Some(connection) = session.ssh_connection_at(generation)
                    {
                        files.save_preview_snapshot(
                            pane,
                            serial,
                            BookmarkPeer::from_connection(&connection),
                            context,
                        )?;
                    }
                }
                PreviewSnapshotSaved(_, generation, serial, result) => {
                    if generation == files.generation {
                        files.finish_preview_snapshot(serial, result);
                    }
                }
                Log(
                    _,
                    generation,
                    serial,
                    log_document::Action::ReviewEntry(page, number, timestamps),
                ) => {
                    if generation == files.generation
                        && may_open_dialog
                        && !self.health.open
                        && let Some(connection) = session.ssh_connection_at(generation)
                        && let Some(capture) =
                            files.take_log_review(serial, page, number, timestamps, review_busy)
                    {
                        let (host, user, port, _) = connection.verified_endpoint();
                        log_review = Some((
                            generation,
                            w11term::diagnostic_text::ssh_endpoint(user, host, port),
                            capture,
                        ));
                    }
                }
                Log(
                    _,
                    generation,
                    serial,
                    log_document::Action::MoveToWindow(page, timestamps),
                ) => {
                    if generation == files.generation
                        && may_open_dialog
                        && !covered
                        && files.open
                        && let Some(connection) = session.ssh_connection_at(generation)
                    {
                        let (host, user, port, _) = connection.verified_endpoint();
                        files.move_log_to_window(
                            serial,
                            w11term::diagnostic_text::ssh_endpoint(user, host, port),
                            page,
                            timestamps,
                            context,
                        );
                    }
                }
                Log(_, generation, serial, log_document::Action::CopyEntry)
                    if generation == files.generation && may_open_dialog =>
                {
                    if let Some(connection) = session.ssh_connection_at(generation) {
                        let (host, user, port, _) = connection.verified_endpoint();
                        files.copy_log_entry(
                            serial,
                            &w11term::diagnostic_text::ssh_endpoint(user, host, port),
                        );
                    }
                }
                Log(_, generation, serial, log_document::Action::Save(kind))
                    if generation == files.generation
                        && may_open_dialog
                        && self.export.pending.is_none() =>
                {
                    if let Some(connection) = session.ssh_connection_at(generation) {
                        let (host, user, port, _) = connection.verified_endpoint();
                        let endpoint = w11term::diagnostic_text::ssh_endpoint(user, host, port);
                        log_export = files
                            .capture_log_export(serial, endpoint, kind)
                            .map(|capture| (generation, serial, kind, capture));
                    }
                }
                Log(_, generation, serial, action) if generation == files.generation => {
                    if matches!(
                        action,
                        log_document::Action::Submit(
                            crate::input::LogNavigation::Back
                                | crate::input::LogNavigation::Forward
                        )
                    ) && (!may_open_dialog
                        || covered
                        || self.disconnect_review.is_some()
                        || self.close_review.is_some()
                        || self.saved_file_comparison.is_some()
                        || self.saved_folder_comparison.is_some()
                        || self.offline_copies.is_some()
                        || session.ssh_connection_generation() != Some(generation))
                    {
                        return Ok(());
                    }
                    if matches!(action, log_document::Action::Poll) {
                        if visible && may_open_dialog {
                            files.poll_log(pane, session, serial, context);
                        }
                    } else {
                        files.log_action(session, serial, action, context);
                    }
                }
                Log(..) => {}
                Markdown(_, generation, serial, action) => {
                    if generation == files.generation {
                        files.markdown_action(pane, serial, action, context);
                    }
                }
                TextReference(_, generation, action) => {
                    if may_open_dialog && generation == files.generation {
                        match action {
                            preview::ReferenceAction::SetWindow(serial) => {
                                if let Some(connection) = session.ssh_connection_at(generation)
                                    && let Some(reference) = files.make_window_reference(
                                        serial,
                                        &BookmarkPeer::from_connection(&connection),
                                    )
                                {
                                    self.window_file_reference = Some(Arc::new(reference));
                                }
                            }
                            preview::ReferenceAction::CompareWindow(serial, expected) => {
                                if let Some(reference) = self
                                    .window_file_reference
                                    .as_ref()
                                    .filter(|reference| expected.as_ptr() == Arc::as_ptr(reference))
                                    && let Some(connection) = session.ssh_connection_at(generation)
                                {
                                    files.compare_window_reference(
                                        pane,
                                        serial,
                                        reference,
                                        BookmarkPeer::from_connection(&connection)
                                            .destination_label(),
                                        context,
                                    );
                                }
                            }
                            preview::ReferenceAction::OpenWindow(target, expected) => {
                                if let Some(reference) = self
                                    .window_file_reference
                                    .as_ref()
                                    .filter(|reference| expected.as_ptr() == Arc::as_ptr(reference))
                                    && let Some(connection) = session.ssh_connection_at(generation)
                                {
                                    files.open_reference_target(
                                        pane,
                                        target,
                                        session,
                                        preview::ComparisonReference::Window {
                                            reference: reference.clone(),
                                            endpoint: BookmarkPeer::from_connection(&connection)
                                                .destination_label(),
                                        },
                                        context,
                                    )?;
                                }
                            }
                            preview::ReferenceAction::ClearWindow(expected) => {
                                if self
                                    .window_file_reference
                                    .as_ref()
                                    .is_some_and(|reference| {
                                        expected.as_ptr() == Arc::as_ptr(reference)
                                    })
                                {
                                    self.window_file_reference = None;
                                }
                            }
                            action => files.reference_action(pane, action, session, context)?,
                        }
                    }
                }
                ReviewPreview(_, generation, serial, revision, choice) => {
                    if may_open_dialog
                        && !covered
                        && generation == files.generation
                        && session.ssh_connection_at(generation).is_some()
                    {
                        text_review = files
                            .take_text_review(
                                serial,
                                &revision,
                                text_available,
                                choice,
                                file_question,
                            )
                            .map(|(target, text)| (generation, target, text));
                    }
                }
                UseDotfilePreview(_, generation, serial) => {
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(profile) = &tab.profile_name
                        && let Some(connection) = session.ssh_connection_at(generation)
                        && let Some((path, text)) = files.dotfile_preview(serial)
                    {
                        dotfile_excerpt = Some((profile.clone(), connection, path, text));
                    }
                }
                ShowFullPreview(_, _, serial, full) => files.show_full_preview(serial, full),
                FindInPreview(_, _, serial, query) => files.find_in_preview(serial, query),
                BytePinEdit(_, generation, serial, revision, edit) => {
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(connection) = session.ssh_connection_at(generation)
                    {
                        files.edit_byte_pin(
                            serial,
                            &revision,
                            edit,
                            &BookmarkPeer::from_connection(&connection),
                            &mut self.window_byte_pin,
                        );
                    }
                }
                action @ (BytePreview(_, generation, serial, _)
                | MovePreviewMatch(_, generation, serial, _))
                    if files.byte_preview_serial() == Some(serial) =>
                {
                    let request = match action {
                        BytePreview(_, _, _, request) => request,
                        MovePreviewMatch(_, _, _, forward) => preview::ByteAction::Submit(forward),
                        _ => unreachable!(),
                    };
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(operation) = files.byte_action(serial, request)
                        && let Err(error) =
                            files.job(pane, session, operation, Step::Preview(serial), context)
                    {
                        files.finish_preview(serial, Err(format!("{error:#}")));
                    }
                }
                BytePreview(..) => {}
                MovePreviewMatch(_, _, serial, forward) => {
                    files.move_preview_match(serial, forward)
                }
                CopySourceLocation(_, generation, serial, position) => {
                    if may_open_dialog && generation == files.generation {
                        files.copy_source_location(serial, position);
                    }
                }
                PinSourceLocation(_, generation, serial, position, expected) => {
                    if may_open_dialog
                        && generation == files.generation
                        && let Some((profile, peer)) = transfer_profile(generation)
                    {
                        files.pin_source_location(
                            serial,
                            position,
                            expected,
                            &self.store,
                            profile,
                            &peer,
                        );
                    }
                }
                CopyChecksum(_, _, serial) => {
                    if may_open_dialog {
                        files.copy_checksum(serial);
                    }
                }
                VerifyChecksum(_, _, serial) => {
                    if may_open_dialog {
                        files.verify_checksum(serial)?;
                    }
                }
                ShowFolderReport(_, _, revision, kind) => {
                    if may_open_dialog
                        && let Some((serial, operation)) = files.start_folder_report(revision, kind)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::FolderReport(serial),
                            context,
                        )
                    {
                        files.finish_folder_report(serial, Err(format!("{error:#}")));
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::Missing(action)) => {
                    if may_open_dialog {
                        files.missing_file_action(pane, session, serial, action, context);
                    }
                }
                FolderReport(_, _, _, ref action)
                    if files.reviewing_missing_file()
                        && !matches!(action, folder_report::Action::Close) => {}
                FolderReport(_, _, serial, folder_report::Action::Refresh) => {
                    if may_open_dialog
                        && let Some(operation) = files.refresh_folder_report(serial)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::FolderReport(serial),
                            context,
                        )
                    {
                        files.finish_folder_report(serial, Err(format!("{error:#}")));
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::Stop) => {
                    files.stop_folder_report(serial);
                }
                FolderReport(_, _, serial, folder_report::Action::Close) => {
                    let reload = files.copied_folder_listing(serial);
                    files.close_folder_report(serial);
                    if let Some(path) = reload
                        && !files.busy()
                    {
                        files.job(
                            pane,
                            session,
                            Operation::Ls { path: path.clone() },
                            Step::Listing(path, None),
                            context,
                        )?;
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::Browse(action)) => {
                    files.browse_folder_comparison(serial, action);
                }
                FolderReport(_, _, serial, folder_report::Action::Verify(action)) => {
                    if may_open_dialog
                        && let Some(operation) =
                            files.comparison_verification_action(serial, action)
                    {
                        files
                            .queue_compared_verification(pane, session, serial, operation, context);
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::ArchiveDigests(action)) => {
                    if may_open_dialog {
                        files.folder_reference_digest_action(
                            pane, session, serial, action, context,
                        )?;
                    }
                }
                FolderReport(
                    _,
                    generation,
                    serial,
                    folder_report::Action::Analyze(revision, choice),
                ) => {
                    if may_open_dialog
                        && !covered
                        && session.ssh_connection_at(generation).is_some()
                    {
                        text_review = files
                            .review_folder_report(
                                serial,
                                &revision,
                                choice,
                                file_question,
                                text_available,
                            )
                            .map(|(target, text)| (generation, target, text));
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::Text(action)) => {
                    if may_open_dialog
                        || matches!(
                            &action,
                            folder_report::text::Action::Prepared(..)
                                | folder_report::text::Action::Exported(..)
                        )
                    {
                        files.compared_text_action(pane, serial, action, context);
                    }
                }
                FolderReport(_, _, serial, folder_report::Action::Reveal { revision, row }) => {
                    if may_open_dialog
                        && let Some(operation) = files.begin_compared_reveal(serial, revision, row)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::RevealCompared(serial, revision),
                            context,
                        )
                    {
                        files.finish_compared_reveal(serial, revision, Err(format!("{error:#}")));
                    }
                }
                ComparedEntryListed(_, generation, serial, revision, reply) => {
                    if generation == files.generation {
                        files.finish_compared_reveal(serial, revision, reply);
                    }
                }
                LocalFolderCaptured(_, generation, serial, result) => {
                    if generation == files.generation {
                        files.finish_local_folder_reference(serial, result);
                    }
                }
                ClearFolderReference(_, generation, revision) => {
                    if generation == files.generation && may_open_dialog {
                        files.clear_folder_reference(revision);
                    }
                }
                CheckDeployment(_, generation, revision) => {
                    if may_open_dialog
                        && generation == files.generation
                        && files.can_report_folder(revision)
                        && let Some(link) = session.ssh_connection_at(generation)
                        && let Some(reference) = files
                            .folder_reference
                            .as_ref()
                            .filter(|reference| reference.saved_source.is_some())
                        && let (Some(pane), Some(generation), Some(path)) = (
                            std::num::NonZeroU64::new(pane),
                            std::num::NonZeroU64::new(generation),
                            files.directory.clone(),
                        )
                    {
                        let (host, user, port, _) = link.verified_endpoint();
                        live_check = Some((
                            w11term::control::SftpFolderSelection {
                                pane,
                                path,
                                connection_generation: Some(generation),
                            },
                            w11term::diagnostic_text::ssh_endpoint(user, host, port),
                            reference.clone(),
                        ));
                        files.end_filter_edit();
                    }
                }
                FolderReferenceArchive(_, generation, action) => {
                    if generation == files.generation {
                        match action {
                            folder_report::archive::Action::Choose { revision, save }
                                if may_open_dialog =>
                            {
                                files.pick_folder_reference_archive(
                                    pane, session, revision, save, context,
                                )?;
                            }
                            folder_report::archive::Action::Finished(serial, result) => {
                                files.finish_folder_reference_archive(serial, result);
                            }
                            folder_report::archive::Action::ChooseDigests {
                                revision,
                                expected,
                            } if may_open_dialog => {
                                files.start_folder_digest_archive(session, revision, &expected)?;
                            }
                            _ => {}
                        }
                    }
                }
                PinnedCopy(_, generation, action) => {
                    if generation == files.generation && may_open_dialog && !covered {
                        files.pinned_copy_action(
                            session,
                            &mut self.pinned_file,
                            action,
                            context,
                        )?;
                    }
                }
                WindowFolderReference(_, generation, action) => {
                    use folder_report::window::Action;
                    if generation == files.generation && may_open_dialog {
                        match action {
                            Action::Pin { revision, expected } => {
                                if let Some(reference) =
                                    files.pin_window_folder_reference(session, revision, &expected)
                                {
                                    self.window_folder_reference = Some(reference);
                                }
                            }
                            Action::Compare { revision, expected } => {
                                if let Some(reference) = self
                                    .window_folder_reference
                                    .as_ref()
                                    .filter(|reference| expected.as_ptr() == Arc::as_ptr(reference))
                                    && let Some((serial, operation)) = files
                                        .start_window_folder_comparison(
                                            revision,
                                            reference.clone(),
                                            session,
                                        )
                                    && let Err(error) = files.job(
                                        pane,
                                        session,
                                        operation,
                                        Step::FolderReport(serial),
                                        context,
                                    )
                                {
                                    files.finish_folder_report(serial, Err(format!("{error:#}")));
                                }
                            }
                            Action::Clear(expected) => {
                                if self
                                    .window_folder_reference
                                    .as_ref()
                                    .is_some_and(|reference| {
                                        expected.as_ptr() == Arc::as_ptr(reference)
                                    })
                                {
                                    self.window_folder_reference = None;
                                }
                            }
                        }
                    }
                }
                OpenLinkTarget(_, _, serial) => {
                    if may_open_dialog
                        && let Some(operation) = files.begin_link_target(serial)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::OpenLinkTarget(serial),
                            context,
                        )
                    {
                        files.link_target_error(serial, format!("{error:#}"));
                    }
                }
                Permissions(_, _, serial, action) => {
                    if may_open_dialog
                        && let Some((mode, operation)) = files.permissions_action(serial, action)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::Permissions(serial, mode),
                            context,
                        )
                    {
                        files.finish_permissions(serial, mode, Err(format!("{error:#}")));
                    }
                }
                StartTextEditor(_, generation, serial) => {
                    if may_open_dialog && files.generation == generation {
                        let peer = session
                            .ssh_connection_at(generation)
                            .map(|connection| BookmarkPeer::from_connection(&connection));
                        files.start_editor(serial, peer);
                    }
                }
                RecentCopies(
                    _,
                    generation,
                    recent_copies::Action::SshReviewReady(ticket, path, update),
                ) if generation == files.generation => {
                    files.finish_recent_ssh_review(ticket, &path, update, may_open_dialog, session);
                }
                RecentCopies(_, generation, action)
                    if generation == files.generation
                        && (may_open_dialog
                            || matches!(
                                action,
                                recent_copies::Action::Listed(..)
                                    | recent_copies::Action::LocalReady(..)
                                    | recent_copies::Action::Close(_)
                            )) =>
                {
                    files.recent_copies_action(pane, action, session, context)?;
                }
                RecentCopies(..) => {}
                ResumeTextEditor(_, serial) => {
                    if may_open_dialog {
                        files.resume_editor(serial);
                    }
                }
                EditorWorkReady(_, id, ticket, result) => {
                    if let Some((save, operation)) = files.finish_editor_work(id, ticket, result) {
                        files.submit_editor_save(pane, session, save, operation, context);
                    }
                }
                TextEditor(_, serial, editor::Action::Refresh) => {
                    if may_open_dialog {
                        files.refresh_editor(pane, serial, session, context);
                    }
                }
                TextEditor(_, serial, editor::Action::UploadCode)
                    if files.wants_deployment_record(serial) =>
                {
                    if may_open_dialog {
                        files.start_editor_work(
                            pane,
                            serial,
                            editor::Action::UploadCode,
                            session,
                            context,
                        );
                    }
                }
                TextEditor(
                    _,
                    serial,
                    action @ (editor::Action::OpenCode
                    | editor::Action::RecoverCode
                    | editor::Action::BrowseCodeCopy
                    | editor::Action::ImportCodeCopy
                    | editor::Action::SaveReviewLocally
                    | editor::Action::ReviewResolved
                    | editor::Action::ReviewCode),
                ) => {
                    if may_open_dialog {
                        files.start_editor_work(pane, serial, action, session, context);
                    }
                }
                TextEditor(_, serial, action) => {
                    if may_open_dialog
                        && let Some((save, operation)) = files.editor_action(serial, action)
                    {
                        files.submit_editor_save(pane, session, save, operation, context);
                    }
                }
                Follow(_, _, enabled) => {
                    if files.open && files.following != enabled {
                        files.following = enabled;
                        files.last_report = None;
                    }
                }
                UploadCopiedHere(_, generation, directory) => {
                    if may_open_dialog && files.can_reveal_path() && files.generation == generation
                    {
                        files.open = true;
                        // This action already handles the current report. A second
                        // browse would hide clipboard errors when Follow is on.
                        files.last_report.clone_from(&frame.reported_directory);
                        self.initial_grid.set(None);
                        crate::input::clear_grid();
                        ensure!(
                            uploads::reported_upload_directory(session, generation, &ssh.host)
                                .as_ref()
                                == Some(&directory),
                            "The SSH shell directory changed. Review the copied items again."
                        );
                        let pending = uploads::PendingCopy::capture(files, &directory)?;
                        files.command_visit = None;
                        files.browse(pane, session, directory, None, context)?;
                        files.reveal = Some(RevealTarget::UploadCopied(pending));
                    }
                }
                action @ (Reveal(..) | RevealPreview(..)) => {
                    let (directory, reveal) = match action {
                        Reveal(_, _, directory, name) => {
                            (directory, name.map(RevealTarget::Existing))
                        }
                        RevealPreview(_, _, directory, name, kind) if may_open_dialog => (
                            directory,
                            Some(RevealTarget::Preview(name, DocumentRequest::Preview(kind))),
                        ),
                        _ => return Ok(()),
                    };
                    if !files.busy() {
                        files.bookmarks = None;
                        files.command_visit = None;
                        files.open = true;
                        files.following = false;
                        self.initial_grid.set(None);
                        crate::input::clear_grid();
                        files.browse(pane, session, directory, None, context)?;
                        files.reveal = reveal;
                    }
                }
                Tick(_) => files.tick(pane, session, may_open_dialog, context, &mut outcome)?,
                CancelTransfer(target) => {
                    files.cancel_transfer(target);
                    outcome = TransferOutcome::Cancelled;
                }
                LinkTargetListed(_, _, serial, result) => files.accept_link_target(serial, result),
                ComparisonReady(_, _, serial, id, result) => {
                    files.finish_comparison(serial, id, result);
                }
                PreviewComparisonExport(_, generation, serial, action) => {
                    if generation == files.generation {
                        match action {
                            preview::ExportAction::Save(id, kind) if may_open_dialog => {
                                files.save_preview_comparison(pane, serial, id, kind, context);
                            }
                            preview::ExportAction::Finished(id, result) => {
                                files.finish_preview_comparison_export(serial, id, result);
                            }
                            preview::ExportAction::Save(..) => {}
                        }
                    }
                }
                ComparisonSource(_, generation, serial, revision) => {
                    if may_open_dialog && generation == files.generation {
                        files.toggle_comparison_source(serial, &revision);
                    }
                }
                ReviewComparison(_, generation, serial, id, action) => {
                    if may_open_dialog && generation == files.generation {
                        files.review_comparison(serial, id, action);
                    }
                }
                RefreshComparison(_, generation, serial, read) => {
                    if may_open_dialog
                        && generation == files.generation
                        && session.ssh_connection_at(generation).is_some()
                        && let Some((attempt, operation)) =
                            files.begin_comparison_refresh(serial, read)
                        && let Err(error) = files.job(
                            pane,
                            session,
                            operation,
                            Step::RefreshComparison(serial, attempt),
                            context,
                        )
                    {
                        files.finish_comparison(serial, attempt, Err(format!("{error:#}")));
                    }
                }
                DraftComparison(_, generation, serial, id) => {
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(connection) = session.ssh_connection_at(generation)
                    {
                        files.start_comparison_editor(
                            serial,
                            id,
                            BookmarkPeer::from_connection(&connection),
                        );
                    }
                }
                DismissComparison(_, generation, serial, id) => {
                    if may_open_dialog && generation == files.generation {
                        files.dismiss_comparison(serial, id);
                    }
                }
                Listed(_, _, path, direction, result) if files.parsing => {
                    files.parsing = false;
                    let comparison = match &files.reveal {
                        Some(RevealTarget::CompareFolder {
                            path: requested,
                            expected,
                        }) if may_open_dialog && files.open => {
                            check_comparison_directory(requested, &path)?;
                            Some(expected.clone())
                        }
                        _ => None,
                    };
                    let preview = match &files.reveal {
                        Some(RevealTarget::Preview(name, kind))
                            if may_open_dialog && files.open =>
                        {
                            Some((name.clone(), kind.clone()))
                        }
                        _ => None,
                    };
                    let upload = files
                        .reveal
                        .take_if(|target| matches!(target, RevealTarget::UploadCopied(_)));
                    files.accept_listing(direction, path, result.map_err(|e| anyhow!("{e}"))?);
                    if let Some(RevealTarget::UploadCopied(pending)) = upload {
                        let current = uploads::reported_upload_directory(
                            session,
                            files.generation,
                            &ssh.host,
                        );
                        if let Err(error) =
                            pending.show(files, current.as_deref(), may_open_dialog && !covered)
                        {
                            files.last_report.clone_from(&frame.reported_directory);
                            return Err(error);
                        }
                    }
                    if let Some(expected) = comparison {
                        context.sender().send(Message::Files(WindowFolderReference(
                            pane,
                            files.generation,
                            folder_report::window::Action::Compare {
                                revision: files.listing_revision,
                                expected,
                            },
                        )));
                    }
                    if let Some((requested, preview)) = preview {
                        let entry = files
                            .page_entries()
                            .find(|entry| {
                                entry.name == requested
                                    && Some(&entry.name) == files.selected.as_ref()
                            })
                            .map(|entry| (entry.name.clone(), entry.kind));
                        if let Some((name, kind)) = entry
                            && let Some(parent) = &files.directory
                        {
                            if kind == ListedKind::Known(EntryKind::File) {
                                let target = FileTarget::Listed(ListedEntry {
                                    parent: parent.clone(),
                                    revision: files.listing_revision,
                                    name,
                                    kind,
                                });
                                let action = match preview {
                                    DocumentRequest::Preview(kind) => {
                                        Preview(pane, files.generation, target, kind)
                                    }
                                    DocumentRequest::Compare(expected) => TextReference(
                                        pane,
                                        files.generation,
                                        preview::ReferenceAction::OpenWindow(target, expected),
                                    ),
                                };
                                context.sender().send(Message::Files(action));
                            } else {
                                files.status = "Select a regular file to preview".into();
                            }
                        }
                    }
                }
                PreparedDrop(target, token, result) => {
                    if files.finish_drop(&target, token) && drop_allowed {
                        files.queue = TransferQueue::dropped(
                            &target,
                            token,
                            result.map_err(anyhow::Error::msg)?,
                        )?;
                        files.transfer_next(pane, session, context)?;
                    } else if previous_transfer.is_some_and(|(id, _)| id == token)
                        && files.preparing_drop.is_none()
                    {
                        files.status = "Cancelled before uploading any dropped items.".into();
                        outcome = TransferOutcome::Cancelled;
                    }
                }
                Picked(_, _, serial, picker, result) => {
                    let accepted = files.finish_picker(serial);
                    if let TransferPicker::ComparePreview(preview) = &picker {
                        files.comparison_picker_changed(*preview);
                    }
                    if !accepted || !may_open_dialog {
                        return Ok(());
                    }
                    if let (TransferPicker::ComparePreview(preview), Err(error)) =
                        (&picker, &result)
                    {
                        files.comparison_picker_failed(*preview, error);
                        return Ok(());
                    }
                    let paths = result.map_err(|e| anyhow!("{e}"))?;
                    if paths.is_empty() {
                        return Ok(());
                    }
                    match picker {
                        TransferPicker::UploadFiles(parent) => {
                            ensure!(
                                files.directory.as_ref() == Some(&parent),
                                "The upload destination changed. Choose the files again."
                            );
                            let id = files.transfer_id(pane);
                            files.queue = TransferQueue::files(
                                paths,
                                &parent,
                                files.replace,
                                files.atomic_uploads,
                                files.preserve_upload_times,
                                id,
                            )?;
                            files.transfer_next(pane, session, context)?;
                        }
                        TransferPicker::UploadFolder(parent) => {
                            let [local] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one folder to upload"))?;
                            let (operation, transfer) =
                                files.prepare_folder_upload(&parent, local)?;
                            files.job(
                                pane,
                                session,
                                operation,
                                Step::Transfer(transfer),
                                context,
                            )?;
                        }
                        TransferPicker::Download(target, verification) => {
                            if matches!(target, FileTarget::Search(..)) {
                                ensure!(!files.busy(), "Another SFTP operation is active");
                            }
                            let [local] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one download destination"))?;
                            let (operation, transfer) =
                                files.download_operation(&target, local, verification)?;
                            files.status = format!("Downloading {}…", target.name());
                            files.job(
                                pane,
                                session,
                                operation,
                                Step::Transfer(transfer),
                                context,
                            )?;
                        }
                        TransferPicker::DownloadMarked => {
                            let [parent] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one download destination folder"))?;
                            let id = files.transfer_id(pane);
                            files.queue = files.download_queue(&parent, id)?;
                            files.marked_downloads = None;
                            files.transfer_next(pane, session, context)?;
                        }
                        TransferPicker::DownloadSearch(serial) => {
                            ensure!(!files.busy(), "Another SFTP operation is active");
                            let [local] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one new download folder"))?;
                            let selection = files.search_download_selection(serial)?;
                            let remote = selection.root().to_owned();
                            files.status = format!("Downloading marked results from {remote}…");
                            let operation = Operation::GetSearch {
                                selection,
                                local: local.clone(),
                                preserve_mtime: files.preserve_mtime,
                            };
                            files.job(
                                pane,
                                session,
                                operation,
                                Step::Transfer(TransferFile::DownloadFolder {
                                    remote,
                                    local,
                                    selected: true,
                                }),
                                context,
                            )?;
                        }
                        TransferPicker::DefaultFolder(kind) => {
                            let direction = kind.direction();
                            let [folder] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one default {direction} folder"))?;
                            let (name, peer) = transfer_profile(files.generation)
                                .context("Choose a connected, saved SSH profile")?;
                            self.store
                                .set_sftp_start_folder(name, &peer, kind, Some(&folder))?;
                            files.status = format!(
                                "Default {direction} folder for {name}: {}",
                                folder.display()
                            );
                        }
                        TransferPicker::ComparePreview(preview) => {
                            let [local] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one local file to compare"))?;
                            files.compare_local(pane, preview, serial, local, context);
                        }
                        TransferPicker::LocalFolderReference(revision) => {
                            let [local] = paths
                                .try_into()
                                .map_err(|_| anyhow!("Choose one Windows folder for comparison"))?;
                            files.start_local_folder_reference(pane, revision, local, context);
                        }
                    }
                }
                UseSourceLocation(_, generation, serial, original) => {
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(dialog) = files.dialog.as_mut().filter(|d| d.serial == serial)
                        && matches!(&dialog.action, EditAction::OpenFile { revision, .. } if *revision == files.listing_revision)
                    {
                        dialog.use_source_location(&original);
                    }
                }
                EditFileLine(_, generation, serial, text) => {
                    if generation == files.generation
                        && let Some(dialog) = files.dialog.as_mut().filter(|d| d.serial == serial)
                        && let EditAction::OpenFile { line, .. } = &mut dialog.action
                    {
                        *line = text;
                    }
                }
                EditName(_, _, serial, name) => {
                    if let Some(dialog) = files.dialog.as_mut().filter(|e| {
                        e.serial == serial
                            && e.destination_picker.is_none()
                            && !matches!(
                                e.action,
                                EditAction::Delete(..)
                                    | EditAction::FolderBatch(FolderBatchKind::Delete, ..)
                            )
                    }) {
                        dialog.name = name;
                    }
                }
                ResumeDownload(_, _, serial, checked) => {
                    if let Some(dialog) = files.dialog.as_mut().filter(|e| {
                        e.serial == serial && matches!(e.action, EditAction::VerifyDownload(_))
                    }) {
                        dialog.resume_download = checked;
                    }
                }
                MoveDestination(_, _, serial, action) => {
                    if may_open_dialog {
                        files.move_destination(pane, serial, action, session, context)?;
                    }
                }
                StopFolderBatch(_, _, id) => files.stop_folder_batch(id),
                RenameMarkedText(_, _, serial, field, value) => {
                    files.edit_rename_marked(serial, field, value);
                }
                ConfirmRenameMarked(_, _, serial) => {
                    if may_open_dialog {
                        files.confirm_rename_marked(pane, session, serial, context)?;
                    } else {
                        files.cancel_entry_dialog();
                    }
                }
                FinishEdit(_, _, serial, result) => {
                    if !may_open_dialog {
                        files.cancel_entry_dialog();
                        return Ok(());
                    }
                    if let Some((
                        EntryDialog {
                            serial: review_id,
                            parent,
                            name,
                            action,
                            resume_download,
                            ..
                        },
                        path,
                    )) = files.finish_edit(serial, result)?
                    {
                        let search_origin = action
                            .search_hit()
                            .map(|(serial, hit)| (serial, hit.clone()));
                        let (change, operation) = match action {
                            EditAction::UploadCopied(review) => {
                                review.upload(files, pane, &path, session, context)?;
                                return Ok(());
                            }
                            EditAction::OpenFile { view, line, .. } => {
                                let request =
                                    match view.reference(self.window_file_reference.as_ref())? {
                                        Some(reference) => {
                                            DocumentRequest::Compare(Arc::downgrade(reference))
                                        }
                                        None => DocumentRequest::Preview(
                                            view.preview(&path, view.parse_position(&path, &line)?),
                                        ),
                                    };
                                files.open = true;
                                self.initial_grid.set(None);
                                crate::input::clear_grid();
                                return files.browse_document(
                                    pane,
                                    session,
                                    &path,
                                    Some(request),
                                    context,
                                );
                            }
                            EditAction::CompareFolder { expected, .. } => {
                                ensure!(
                                    self.window_folder_reference.as_ref().is_some_and(
                                        |reference| { Arc::as_ptr(reference) == expected.as_ptr() }
                                    ),
                                    "The window folder reference changed. Reopen the comparison."
                                );
                                files.open = true;
                                self.initial_grid.set(None);
                                crate::input::clear_grid();
                                files.browse_named(
                                    pane,
                                    session,
                                    path.clone(),
                                    format!("comparison folder {path}"),
                                    None,
                                    context,
                                )?;
                                files.reveal = Some(RevealTarget::CompareFolder { path, expected });
                                return Ok(());
                            }
                            EditAction::GoToFolder { .. } => {
                                return files.browse_named(
                                    pane,
                                    session,
                                    path,
                                    format!("folder {name}"),
                                    None,
                                    context,
                                );
                            }
                            EditAction::RestoreCopy(review) => {
                                ensure!(
                                    files.editor.is_none()
                                        && session.ssh_connection_at(files.generation).is_some(),
                                    "The SSH editor is unavailable. Open the saved copy again."
                                );
                                files.open_recovered_editor(path, &review.text);
                                return Ok(());
                            }
                            EditAction::Delete(target, kind) => {
                                files.status = format!("Deleting {path}…");
                                let (_, name) = target.into_location();
                                (
                                    EntryChange::Delete(name),
                                    Operation::RemoveEntry {
                                        path,
                                        kind,
                                        check_parent: search_origin.is_some(),
                                    },
                                )
                            }
                            EditAction::VerifyDownload(target) => {
                                context.sender().send(Message::Files(Pick(
                                    pane,
                                    files.generation,
                                    files.listing_revision,
                                    TransferPicker::Download(
                                        target,
                                        Some(DownloadVerification {
                                            sha256: path,
                                            resume: resume_download,
                                        }),
                                    ),
                                )));
                                return Ok(());
                            }
                            EditAction::Rename(entry) => {
                                files.status = format!("Renaming {} to {name}…", entry.name);
                                let from = entry_path(&entry.parent, &entry.name)?;
                                (
                                    EntryChange::Rename {
                                        from: entry.name,
                                        to: name,
                                    },
                                    Operation::RenameEntry {
                                        from,
                                        to: path,
                                        search_kind: None,
                                    },
                                )
                            }
                            EditAction::RenameSearch(_, hit) => {
                                let from = entry_path(&hit.parent, &hit.name)?;
                                files.status = format!("Renaming {from} to {name}…");
                                (
                                    EntryChange::Rename {
                                        from: hit.name,
                                        to: name,
                                    },
                                    Operation::RenameEntry {
                                        from,
                                        to: path,
                                        search_kind: hit.kind,
                                    },
                                )
                            }
                            EditAction::Move(target, kind) => {
                                let from = entry_path(target.parent(), target.name())?;
                                files.status = format!("Moving {from} to {path}…");
                                (
                                    EntryChange::Move {
                                        name: target.name().to_owned(),
                                        directory: path.clone(),
                                    },
                                    Operation::MoveEntry {
                                        from,
                                        directory: path,
                                        kind,
                                        destination_is_canonical: false,
                                    },
                                )
                            }
                            EditAction::Copy(target, mode) => {
                                let from = entry_path(target.parent(), target.name())?;
                                files.status = format!("Copying {from} to {path}…");
                                let (name, directory, destination) = match mode {
                                    CopyFileMode::ToFolder => (
                                        target.name().to_owned(),
                                        path.clone(),
                                        CopyDestination::Folder {
                                            directory: path,
                                            is_canonical: false,
                                        },
                                    ),
                                    CopyFileMode::Duplicate => (
                                        name.clone(),
                                        target.parent().to_owned(),
                                        CopyDestination::Sibling { name },
                                    ),
                                };
                                (
                                    EntryChange::Copy {
                                        name,
                                        directory,
                                        size: None,
                                    },
                                    Operation::CopyEntry { from, destination },
                                )
                            }
                            EditAction::FolderBatch(kind, origin, hits) => {
                                let batch =
                                    folder_batch::Batch::new(review_id, kind, origin, hits, path)?;
                                return files.start_folder_batch(pane, session, batch, context);
                            }
                            EditAction::RenameMarked(_) => {
                                bail!("Confirm the rename from its preview")
                            }
                            EditAction::Create => {
                                files.status = format!("Creating folder {name}…");
                                (
                                    EntryChange::CreateFolder(name),
                                    Operation::Mkdir {
                                        path,
                                        attrs: Default::default(),
                                    },
                                )
                            }
                        };
                        let parent = parent.context("Missing remote directory")?;
                        let removing_listed = search_origin.is_none()
                            && matches!(change, EntryChange::Delete(_) | EntryChange::Move { .. });
                        files.job(
                            pane,
                            session,
                            operation,
                            Step::Change {
                                parent,
                                change,
                                search_origin,
                            },
                            context,
                        )?;
                        if removing_listed {
                            files.listing_revision = files.listing_revision.wrapping_add(1);
                            files.selected = None;
                        }
                    }
                }
                Preview(_, _, target, kind) => {
                    if may_open_dialog
                        && files.open
                        && (!files.busy() || matches!(kind, PreviewKind::Checksum(_)))
                    {
                        let (serial, operation) = files.begin_preview(target, kind)?;
                        let step = if matches!(kind, PreviewKind::Log(_)) {
                            Step::Log(serial)
                        } else {
                            Step::Preview(serial)
                        };
                        if let Err(error) = files.job(pane, session, operation, step, context) {
                            let reply = Err(format!("{error:#}"));
                            if matches!(kind, PreviewKind::Log(_)) {
                                files.update_log(pane, serial, reply, context);
                            } else {
                                files.finish_preview(serial, reply);
                            }
                        }
                    }
                }
                SetTailFollow(_, generation, serial, enabled) => {
                    if may_open_dialog && generation == files.generation {
                        files.set_tail_follow(pane, serial, enabled, context);
                    }
                }
                SetTailLocalTimestamps(_, generation, serial, enabled) => {
                    if may_open_dialog && generation == files.generation {
                        files.set_tail_local_timestamps(serial, enabled);
                    }
                }
                action @ (RefreshTail(_, generation, serial) | PollTail(_, generation, serial)) => {
                    let read = if matches!(action, PollTail(..)) {
                        preview::TailRead::Follow
                    } else {
                        preview::TailRead::Manual
                    };
                    if may_open_dialog
                        && generation == files.generation
                        && let Some(operation) = files.begin_tail_refresh(serial, read)
                        && let Err(error) =
                            files.job(pane, session, operation, Step::Preview(serial), context)
                    {
                        files.finish_preview(serial, Err(format!("{error:#}")));
                    }
                }
                _ if !files.open
                    || (files.busy()
                        && !matches!(action, Pick(_, _, _, TransferPicker::ComparePreview(_)))) => {
                }
                EditFilter(_, _, revision, enabled) => {
                    if enabled && files.directory.is_some() && may_open_dialog {
                        if !files.filter_editing() {
                            files.filter_input = Some(ElementRef::new());
                            context.sender().send(Message::Files(FocusFilter(
                                pane,
                                files.generation,
                                revision,
                                0,
                            )));
                        }
                    } else {
                        files.end_filter_edit();
                    }
                }
                FocusFilter(_, generation, revision, attempt) => {
                    if let Some(input) = &files.filter_input {
                        let next = FocusFilter(pane, generation, revision, attempt + 1);
                        focus_file_input(input, attempt, next, context);
                    }
                }
                Filter(_, _, _, edit) => {
                    if files.filter_editing() {
                        match edit {
                            FilenameFilterEdit::Query(query) => files.set_filter(query),
                            FilenameFilterEdit::Fuzzy(enabled) => files.set_filter_fuzzy(enabled),
                            FilenameFilterEdit::ToggleHelp => {
                                files.filter_show_help = !files.filter_show_help;
                            }
                        }
                    }
                }
                ClearFilter(..) => files.set_filter(String::new()),
                Sort(_, _, _, order) => files.set_sort_order(order),
                History(_, generation, revision, direction) => {
                    if may_open_dialog
                        && let Some(path) = files
                            .history_target(generation, revision, direction)
                            .map(str::to_owned)
                    {
                        let description = format!("folder {path}");
                        files.browse_named(
                            pane,
                            session,
                            path,
                            description,
                            Some(direction),
                            context,
                        )?;
                    }
                }
                GoToFolder(_, _, revision) => {
                    if may_open_dialog {
                        files.begin_go_to_folder(revision);
                    }
                }
                NewTextFile(_, _, revision) => {
                    if may_open_dialog {
                        files.start_new_editor(revision);
                    }
                }
                NewFolder(_, _, parent)
                    if frame.prompt.is_none() && self.title_editor.is_none() =>
                {
                    files.end_filter_edit();
                    files.begin_edit(parent, EditAction::Create)?;
                }
                Rename(_, _, entry) if frame.prompt.is_none() && self.title_editor.is_none() => {
                    files.end_filter_edit();
                    files.begin_edit(entry.parent.clone(), EditAction::Rename(entry))?;
                }
                MoveEntry(_, _, target) if may_open_dialog => files.begin_move_entry(target)?,
                CopyEntry(_, _, target, mode) if may_open_dialog => {
                    files.begin_copy_entry(target, mode)?
                }
                StartFolderBatch(_, _, revision, kind) if may_open_dialog => {
                    files.begin_folder_batch(kind, FolderBatchOrigin::Listing(revision))?;
                }
                VerifyDownload(_, _, entry) => {
                    if !may_open_dialog {
                        return Ok(());
                    }
                    files.begin_verified_download(FileTarget::Listed(entry), String::new())?;
                }
                Delete(_, _, entry) if may_open_dialog => {
                    files.check_selected(&entry)?;
                    files.end_filter_edit();
                    let path = delete_path(&entry.parent, &entry.name)?;
                    match entry.kind {
                        ListedKind::Known(kind) => files.begin_edit(
                            entry.parent.clone(),
                            EditAction::Delete(FileTarget::Listed(entry), kind),
                        )?,
                        ListedKind::Missing => {
                            files.status = format!("Checking {}…", entry.name);
                            files.job(
                                pane,
                                session,
                                Operation::Lstat { path },
                                Step::IdentifyDelete(entry),
                                context,
                            )?;
                        }
                        ListedKind::Unsupported => {
                            bail!("Could not delete {}: unsupported file type", entry.name)
                        }
                    }
                }
                NewFolder(..) | Rename(..) | MoveEntry(..) | CopyEntry(..)
                | StartFolderBatch(..) | Delete(..) => {}
                Browse(_, _, _, navigation) => {
                    if !files.open || files.busy() || !may_open_dialog {
                        return Ok(());
                    }
                    let path = match navigation {
                        FolderNavigation::Refresh => {
                            files.directory.clone().unwrap_or_else(|| ".".into())
                        }
                        FolderNavigation::Ancestor(levels) => {
                            let Some((folder, _)) = files
                                .directory
                                .as_deref()
                                .and_then(|path| ancestors::target(path, levels))
                            else {
                                return Ok(());
                            };
                            files.following = false;
                            folder.to_owned()
                        }
                        FolderNavigation::Up => {
                            let Some(folder) = files.directory.as_deref().filter(|p| *p != "/")
                            else {
                                return Ok(());
                            };
                            files.following = false;
                            format!("{}/..", folder.trim_end_matches('/'))
                        }
                    };
                    files.browse(pane, session, path, None, context)?;
                    files.reveal = Some(RevealTarget::Navigation(navigation));
                }
                Choose(_, _, entry) => {
                    if files.marked_downloads.is_none() && files.has_entry(&entry) {
                        files.selected = Some(entry.name);
                        files.end_filter_edit();
                    }
                }
                SelectDownloads(_, _, _, enabled) => {
                    if may_open_dialog
                        && files.open
                        && files.directory.is_some()
                        && !files.busy()
                        && enabled != files.marked_downloads.is_some()
                    {
                        files.selected = None;
                        files.end_filter_edit();
                        files.marked_downloads = enabled.then(BTreeSet::new);
                        files.marks_revision = files.marks_revision.wrapping_add(1);
                    }
                }
                MarkDownload(_, _, entry, checked) => {
                    if may_open_dialog {
                        files.set_download_mark(entry, checked);
                    }
                }
                BulkListingMarks(_, _, _, filter, change) => {
                    files.bulk_listing_marks(filter, change)
                }
                AppendPaths(_, generation, revision, paths) => {
                    if generation == files.generation
                        && generation == frame.connection_generation
                        && may_open_dialog
                        && !covered
                        && !dialog_was_open
                        && files.open
                    {
                        match files.draft_arguments(revision, &paths) {
                            Ok(args) => draft_paths = Some((generation, args)),
                            Err(error) => {
                                files.draft_feedback(format!("Draft unchanged · {error}"))
                            }
                        }
                    }
                }
                CopyMarkedArguments(_, generation, revision, marks) => {
                    if generation == files.generation
                        && may_open_dialog
                        && let Some(parent) = files.path_to_copy(revision, None)
                    {
                        files.status = match files.marked_arguments(&parent, marks).and_then(
                            |(count, args)| {
                                w11term::clipboard::write(&args)?;
                                Ok(count)
                            },
                        ) {
                            Ok(1) => "Copied 1 path for a POSIX shell".into(),
                            Ok(count) => format!("Copied {count} paths for a POSIX shell"),
                            Err(error) => format!("Could not copy paths: {error}"),
                        };
                    }
                }
                CopyPath(_, generation, revision, entry, format) => {
                    if generation == files.generation
                        && may_open_dialog
                        && let Some(path) = files.path_to_copy(revision, entry.as_ref())
                    {
                        files.status = match format.copy(&path) {
                            Ok(()) if matches!(format, PathFormat::Shell) => {
                                "Copied path for a POSIX shell".into()
                            }
                            Ok(()) if entry.is_some() => "Copied selected path".into(),
                            Ok(()) => "Copied directory path".into(),
                            Err(error) => format!("Could not copy path: {error}"),
                        };
                    }
                }
                OpenEntry(_, _, entry) => {
                    let path = files.selected_path(&entry)?;
                    files.following = false;
                    files.browse(pane, session, path, None, context)?;
                }
                Page(_, _, _, page) => {
                    files.end_filter_edit();
                    files.set_page(page);
                }
                OptionsExpanded(_, _, expanded) => files.options_expanded = expanded,
                Replace(_, _, replace) => files.replace = replace,
                PreserveMtime(_, _, enabled) => files.preserve_mtime = enabled,
                AtomicUploads(_, _, atomic) => files.atomic_uploads = atomic,
                PreserveUploadTimes(_, _, enabled) => files.preserve_upload_times = enabled,
                UploadCopied(target) => {
                    if may_open_dialog
                        && !dialog_was_open
                        && session.ssh_connection_generation() == Some(files.generation)
                    {
                        files.review_copied_items(target)?;
                    }
                }
                Drop(target, paths) => {
                    if drop_allowed {
                        files.classify_drop(target, paths, session, context);
                    }
                }
                #[cfg(feature = "ui-smoke")]
                SmokeDrop(target, fixture) => {
                    context.spawn_background(move |_| {
                        Message::Files(target.fixture(&fixture).unwrap_or_else(|error| {
                            eprintln!("Could not read smoke drop items: {error:#}");
                            target.data(DroppedData::Unsupported)
                        }))
                    });
                }
                Pick(_, _, revision, picker) => {
                    if !may_open_dialog
                        || files.picking.is_some()
                        || matches!(
                            picker,
                            TransferPicker::ComparePreview(serial)
                                if !files.can_compare_local(serial)
                        )
                        || (matches!(
                            picker,
                            TransferPicker::DownloadMarked
                                | TransferPicker::DownloadSearch(_)
                                | TransferPicker::DefaultFolder(_)
                                | TransferPicker::Download(FileTarget::Search(..), _)
                        ) && files.busy())
                        || revision != files.listing_revision
                        || files.bookmarks.is_some()
                    {
                        return Ok(());
                    }
                    let purpose = picker.purpose(files)?;
                    let mut initial_folder = None;
                    if let Some(kind) = picker.start_folder() {
                        let profile = transfer_profile(files.generation);
                        if matches!(picker, TransferPicker::DefaultFolder(_)) {
                            let (name, peer) =
                                profile.context("Choose a connected, saved SSH profile")?;
                            initial_folder = self.store.sftp_start_folder(name, &peer, kind)?;
                        } else if let Some((name, peer)) = profile {
                            initial_folder = self
                                .store
                                .sftp_start_folder(name, &peer, kind)
                                .ok()
                                .flatten();
                        }
                    }
                    let owner = crate::input::window().context("Window is not ready")?.0 as usize;
                    files.end_filter_edit();
                    let serial = files.start_picker();
                    if let TransferPicker::ComparePreview(preview) = &picker {
                        files.comparison_picker_changed(*preview);
                    }
                    let generation = files.generation;
                    let reject = Message::Files(Picked(
                        pane,
                        generation,
                        serial,
                        picker.clone(),
                        Err("File picker unavailable".into()),
                    ));
                    context.spawn_background_with_rejection(
                        move |_| {
                            let result =
                                file_picker::pick_paths_from_folder(owner, purpose, initial_folder)
                                    .map_err(|error| format!("{error:#}"));
                            Message::Files(Picked(pane, generation, serial, picker, result))
                        },
                        reject,
                    );
                }
                Listed(..) => {}
            }
            Ok(())
        })();
        if let Err(error) = result {
            files.status = match (files.opening_target.take(), files.reveal.take()) {
                (Some(target), _) => format!("Could not open {target}: {error:#}"),
                (_, Some(RevealTarget::Changed(change))) => {
                    format!(
                        "{}, but refreshing the directory failed: {error:#}",
                        change.completed()
                    )
                }
                _ => match files.move_listing_refresh.take() {
                    Some(refresh) => {
                        format!("{}. Directory refresh failed: {error:#}", refresh.note)
                    }
                    None => format!("{error:#}"),
                },
            };
            if files.transfer_file().is_none() {
                files.finish_transfer_queue();
            }
            files.cached.borrow_mut().take();
        }
        files.publish_ended_transfer(session, previous_transfer, !visible || !files.open, outcome);
        if visible {
            let files_closed = drawer_was_open && !tab.files.open;
            let connection_generation = session.health_connection_generation();
            let return_to_terminal = finish_filter && !tab.files.filter_editing();
            if drawer_was_open != tab.files.open {
                self.header.borrow_mut().take();
            }
            if !keep_directory {
                tab.follow_shell_directory(&frame, context);
            }
            if drawer_was_open != tab.files.open
                || dialog_was_open != tab.files.entry_dialog_open()
                || was_editing != tab.files.filter_editing()
                || search_before != tab.files.keyboard_search(pane)
            {
                self.connection_ui(id);
            }
            if return_to_terminal {
                self.keyboard.finish_drawer_edit();
            }
            if files_closed {
                self.resume_health_after_files(pane, connection_generation);
            }
        }
        if let Some((generation, args)) = draft_paths {
            let result = self.open_path_draft(pane, generation, &args, context);
            if let Some(super::Page::Terminal(tab)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
            {
                tab.files.draft_feedback(match result {
                    Ok(()) => "Added to this pane’s command draft".into(),
                    Err(reason) => format!("Draft unchanged · {reason}"),
                });
            }
        }
        if let Some((profile, connection, path, text)) = dotfile_excerpt {
            self.open_profile_dotfile_excerpt(
                &profile,
                connection.verified_endpoint(),
                path,
                text,
                context,
            );
        }
        if let Some((generation, target, text)) = text_review {
            let visit = self.tabs.get(id).and_then(|tab| match &tab.page {
                super::Page::Terminal(tab) => tab.files.analysis_visit(id, pane),
                _ => None,
            });
            if self.review_file_text(Some((pane, generation)), target, text, context)
                && let Some(active) = self.tabs.active_id()
                && let Some(super::Page::OpenRouter(page)) =
                    self.tabs.get_mut(active).map(|tab| &mut tab.page)
            {
                page.file_return = visit.map(analysis::Return::Live);
            } else if self.tabs.active_id() == Some(id) {
                self.resume_file_snapshot();
                self.connection_ui(id);
            }
        }
        if let Some((generation, endpoint, capture)) = log_review {
            self.review_sftp_log((pane, generation), endpoint, capture, context);
        }
        if let Some((generation, serial, kind, capture)) = log_export {
            let wake = self.ui_wake.clone();
            self.begin_text_export(
                text_export::Subject::SftpLog {
                    pane,
                    generation,
                    serial,
                    kind,
                },
                move |file| {
                    // Progress is optional. Completion always uses the export task.
                    let _ = wake.try_send(UiWork::SftpLogWriting(
                        pane,
                        generation,
                        serial,
                        kind,
                        capture.ticket.clone(),
                    ));
                    capture.write(file)
                },
                context,
            );
        }
        if let Some((target, destination, reference)) = live_check {
            self.open_live_folder_check(target, destination, reference, context);
        }
    }

    pub(super) fn finish_sftp_log_export(
        &mut self,
        pane: u64,
        generation: u64,
        serial: u64,
        status: Option<String>,
        context: &ComponentContext<Self>,
    ) {
        self.file_action(
            FileAction::Log(
                pane,
                generation,
                serial,
                log_document::Action::ExportFinished(status),
            ),
            context,
        );
    }
}

#[cfg(feature = "ui-smoke")]
impl TerminalApp {
    pub(super) fn file_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        let local = PathBuf::from(
            std::env::var_os("W11TERM_FILE_SMOKE").expect("isolated transfer directory"),
        );
        assert!(local.is_absolute());
        let id = self
            .tabs
            .entries()
            .iter()
            .find(|e| e.value.profile_name() == Some("fixture"))
            .expect("fixture pane")
            .id;
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
        else {
            panic!("expected SSH pane")
        };
        assert!(matches!(&tab.source, Source::Ssh(ssh) if ssh.host == "127.0.0.1"));
        let pane = tab.session.pane_id;
        let files = &tab.files;
        let status = files.status.clone();
        let upload = DropTarget::new(pane, files, files.directory.as_deref().unwrap_or("")).data(
            DroppedData::StorageItems(vec![windows_reactor::DroppedStorageItem {
                name: "upload.bin".into(),
                path: local.join("upload.bin").to_str().unwrap().into(),
            }]),
        );
        let next = match step {
            0 if tab.session.frames.load().reported_directory.is_none() => 0,
            0 => {
                let frame = tab.session.frames.load();
                let command = frame.command_history.back().expect("fixture shell status");
                assert_eq!(command.output.as_deref(), Ok("fixture status\r\n"));
                assert_eq!(command.exit_code, Some(7));
                assert_eq!(frame.copy_output_unavailable(), None);
                self.update(super::tab_menu_message("Command history".into()), context);
                self.history_smoke_select_older(context);
                8
            }
            8 => {
                self.history_smoke_verify_older(context);
                self.update(
                    Message::History(super::command_history::Action::InPane(
                        pane,
                        super::command_history::HistoryAction::Return,
                    )),
                    context,
                );
                assert_eq!(self.tabs.active_id(), Some(id));
                self.file_action(FileAction::Toggle, context);
                1
            }
            _ if files.busy() => step,
            1 => {
                assert_eq!(files.directory.as_deref(), Some("/"), "{status}");
                assert!(self.active_drawer() == Some(super::ActiveDrawer::Files));
                for cover in [super::ActiveDrawer::Health, super::ActiveDrawer::FlameGraph] {
                    self.health.open = cover == super::ActiveDrawer::Health;
                    self.flame_graph.open = cover == super::ActiveDrawer::FlameGraph;
                    assert!(self.active_drawer() == Some(cover));
                    // A programmatic uncheck must not close the underlying drawer.
                    self.update(Message::SetTitleFiles(pane, false), context);
                    assert!(self.active_drawer() == Some(cover));
                    self.update(Message::SetTitleFiles(pane, true), context);
                    assert!(self.active_drawer() == Some(super::ActiveDrawer::Files));
                }
                self.update(super::tab_menu_message("Open files here".into()), context);
                6
            }
            6 => {
                assert_eq!(
                    files.directory.as_deref(),
                    Some("/shell directory"),
                    "{status}"
                );
                self.file_action(upload, context);
                // The transfer should still finish on its original SSH channel after
                // a tab selection change. An ordinary demo tab owns a different transport.
                self.open("Other pane".into(), Source::Demo, None, context);
                2
            }
            2 => {
                assert!(status.starts_with("Uploaded upload.bin"), "{status}");
                assert!(files.entries.iter().any(|e| e.name == "upload.bin"));
                self.tabs.select(id);
                self.activate(context);
                self.file_action(upload, context);
                3
            }
            3 => {
                assert!(
                    status.contains("replacing files is off"),
                    "Expected overwrite refusal, got {status}"
                );
                let entry = ListedEntry {
                    parent: files.directory.clone().unwrap(),
                    revision: files.listing_revision,
                    name: "upload.bin".into(),
                    kind: files
                        .entries
                        .iter()
                        .find(|e| e.name == "upload.bin")
                        .unwrap()
                        .kind,
                };
                let Page::Terminal(tab) = &mut self.tabs.get_mut(id).unwrap().page else {
                    unreachable!()
                };
                let serial = tab.files.start_picker();
                tab.files.selected = Some(entry.name.clone());
                let generation = tab.files.generation;
                self.file_action(
                    FileAction::Picked(
                        pane,
                        generation,
                        serial,
                        TransferPicker::Download(FileTarget::Listed(entry), None),
                        Ok(vec![local.join("download.bin")]),
                    ),
                    context,
                );
                4
            }
            4 => {
                assert!(status.starts_with("Downloaded "), "{status}");
                let metrics = tab.surface.metrics.get();
                let (cols, rows) = (metrics.cols + 3, metrics.rows);
                context.spawn_background(move |_| {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(w11term::control::call(
                            Some(std::process::id()),
                            &w11term::control::Request::Resize { pane, cols, rows },
                        ));
                    match result {
                        Ok(reply) if reply.ok => Message::Smoke(5),
                        other => {
                            eprintln!("Unable to resize with the drawer open: {other:?}");
                            Message::Smoke(u8::MAX)
                        }
                    }
                });
                return;
            }
            5 => {
                self.update(tab_menu_message("Keyboard hints".into()), context);
                assert!(self.hints.borrow().as_ref().is_some_and(|h| {
                    h.visible_labels()
                        .any(|(item, _)| item.label == "a" && item.target.text() == "src/trace.rs")
                }));
                use windows::Win32::{
                    Foundation::{LPARAM, WPARAM},
                    UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP},
                };
                let window = crate::input::window().unwrap();
                for &key in b"AR" {
                    for message in [WM_KEYDOWN, WM_KEYUP] {
                        unsafe {
                            PostMessageW(Some(window), message, WPARAM(key as usize), LPARAM(1))
                                .unwrap();
                        }
                    }
                }
                7
            }
            7 if files.directory.as_deref() != Some("/shell directory/src") => 7,
            7 => {
                assert_eq!(files.selected.as_deref(), Some("trace.rs"));
                assert!(self.hints.borrow().is_none());
                self.file_action(FileAction::Follow(pane, files.generation, true), context);
                9
            }
            9 => {
                assert_eq!(
                    files.directory.as_deref(),
                    Some("/shell directory"),
                    "{status}"
                );
                // The loopback shell echoes terminal output over the established SSH channel.
                let (ack, _) = oneshot::channel();
                tab.session
                    .input
                    .send(Command::Raw(
                        b"\x1b]7;file://127.0.0.1/shell%20directory/src\x07".to_vec(),
                        ack,
                    ))
                    .unwrap();
                10
            }
            10 if files.directory.as_deref() != Some("/shell directory/src") => 10,
            10 => {
                assert!(files.entries.iter().any(|entry| entry.name == "trace.rs"));
                self.file_action(
                    FileAction::Reveal(pane, files.generation, "/".into(), None),
                    context,
                );
                11
            }
            11 => {
                assert_eq!(files.directory.as_deref(), Some("/"), "{status}");
                assert!(!files.following);
                let (ack, _) = oneshot::channel();
                tab.session
                    .input
                    .send(Command::Raw(
                        b"\x1b]7;file://127.0.0.1/shell%20directory\x07".to_vec(),
                        ack,
                    ))
                    .unwrap();
                12
            }
            12 if tab.session.frames.load().reported_directory.as_deref()
                != Some("file://127.0.0.1/shell%20directory") =>
            {
                12
            }
            12 => {
                assert_eq!(files.directory.as_deref(), Some("/"));
                let groups: Vec<_> = self.tabs.headers().into_iter().map(|h| h.id).collect();
                for group in groups {
                    self.close_tab(group, context);
                }
                eprintln!("File drawer smoke passed");
                return;
            }
            _ => panic!("Unknown file smoke step"),
        };
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(120));
            Message::Smoke(next)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_cancellable_bulk_reads_use_the_transfer_timeout() {
        let cancel = TransferCancel::default();
        let path = "/var/log/server.log".to_owned();
        let (_, full_log) = log_document::Document::open(path.clone(), LogStart::Page(None));
        let whole_file = Operation::Sha256 {
            path: path.clone(),
            max_bytes: None,
        };
        let reference = Arc::new(FolderInventory {
            root: "/baseline".into(),
            origin: Default::default(),
            entries: Default::default(),
            saved_source: None,
            sha256: Default::default(),
            inventory_scope: None,
        });
        for (step, operation) in [
            (Step::Log(1), full_log),
            (Step::Preview(2), whole_file),
            (
                Step::FolderReport(3),
                Operation::HashFolderReference {
                    reference,
                    sha256_paths: vec!["server.log".into()],
                },
            ),
            (
                Step::VerifyCompared(4),
                Operation::VerifyComparedFile {
                    reference_root: "/baseline".into(),
                    reference_origin: Default::default(),
                    current_root: "/var/log".into(),
                    relative: "server.log".into(),
                },
            ),
        ] {
            assert_eq!(
                step.timeout(&operation, Some(&cancel)),
                Duration::from_secs(TRANSFER_TIMEOUT)
            );
            assert_eq!(
                step.timeout(&operation, None),
                Duration::from_secs(DEFAULT_TIMEOUT)
            );
        }
        for (step, operation) in [
            (
                Step::Log(1),
                Operation::CaptureLog {
                    path: path.clone(),
                    output: None,
                    previous: None,
                },
            ),
            (
                Step::Preview(2),
                Operation::Sha256 {
                    path: path.clone(),
                    max_bytes: Some(4096),
                },
            ),
            (Step::Preview(3), Operation::PreviewTail { path }),
        ] {
            assert_eq!(
                step.timeout(&operation, Some(&cancel)),
                Duration::from_secs(DEFAULT_TIMEOUT)
            );
        }
        assert_eq!(
            Step::MoveDestination(4, 2).timeout(&Operation::Realpath { path: "/".into() }, None),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn listing_sizes_round_to_short_binary_units_without_losing_zero() {
        for (size, label) in [
            (0, "0 B"),
            (1, "1 B"),
            (1023, "1023 B"),
            (1024, "1 KiB"),
            (1536, "1.5 KiB"),
            ((1 << 20) - 52, "1023.9 KiB"),
            ((1 << 20) - 51, "1 MiB"),
            (5 << 30, "5 GiB"),
            (u64::MAX, "16 EiB"),
        ] {
            assert_eq!(listing_size_label(size), label);
        }
    }
    fn listing() -> Vec<Entry> {
        (0..78)
            .map(|index| Entry {
                mtime: None,
                size: None,
                name: if index % 2 == 0 {
                    format!("{index:02} [Ångström] 雪")
                } else {
                    format!("{index:02} plain")
                },
                kind: ListedKind::Known(EntryKind::File),
            })
            .collect()
    }

    #[test]
    fn toolbar_back_stops_at_the_health_visit_without_erasing_files_history() {
        use HistoryDirection::Back;
        let mut drawer = FileDrawer {
            open: true,
            generation: 3,
            ..Default::default()
        };
        drawer.accept_listing(None, "/prior".into(), vec![]);
        drawer.begin_parent_visit();
        drawer.accept_listing(None, "/work".into(), vec![]);
        drawer.accept_listing(None, "/work".into(), vec![]); // Refresh
        assert!(matches!(
            drawer.back_message(2, true),
            Some(Message::Files(FileAction::Close(2)))
        ));
        assert!(matches!(
            drawer.back_message(2, false),
            Some(Message::Files(FileAction::History(2, 3, _, Back)))
        ));
        assert_eq!(drawer.history.target(Back), Some("/prior"));

        drawer.accept_listing(None, "/work/reports".into(), vec![]);
        assert!(matches!(
            drawer.back_message(2, true),
            Some(Message::Files(FileAction::History(2, 3, _, Back)))
        ));
        drawer.accept_listing(Some(Back), "/work".into(), vec![]);
        assert!(matches!(
            drawer.back_message(2, true),
            Some(Message::Files(FileAction::Close(2)))
        ));

        // A second reveal may resolve to the same folder while forward
        // history still exists. Neither it nor a failed listing should
        // make toolbar Back fall through to /prior.
        drawer.begin_parent_visit();
        assert!(matches!(
            drawer.back_message(2, true),
            Some(Message::Files(FileAction::Close(2)))
        ));
        drawer.accept_listing(None, "/work".into(), vec![]);
        assert!(matches!(
            drawer.back_message(2, true),
            Some(Message::Files(FileAction::Close(2)))
        ));
        assert_eq!(drawer.history.target(Back), Some("/prior"));
    }

    #[test]
    fn mouse_forward_only_follows_an_available_listing_on_the_same_connection() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 3,
            ..Default::default()
        };
        drawer.accept_listing(None, "/work".into(), vec![]);
        drawer.accept_listing(None, "/srv".into(), vec![]);
        assert!(drawer.forward_message(5, 3).is_none());
        drawer.accept_listing(Some(HistoryDirection::Back), "/work".into(), vec![]);
        assert!(matches!(drawer.forward_message(5, 3),
            Some(Message::Files(FileAction::History(5, 3, revision, HistoryDirection::Forward)))
                if revision == drawer.listing_revision));
        assert!(drawer.forward_message(5, 4).is_none());
        drawer.filter_input = Some(ElementRef::new());
        assert!(drawer.forward_message(5, 3).is_none());
        drawer.end_filter_edit();
        drawer.parsing = true;
        assert!(drawer.forward_message(5, 3).is_none());
        drawer.parsing = false;
        drawer.open = false;
        assert!(drawer.forward_message(5, 3).is_none());
    }

    #[test]
    fn folder_history_uses_displayed_listings_and_current_connection() {
        use HistoryDirection::{Back, Forward};
        let mut drawer = FileDrawer {
            open: true,
            generation: 3,
            ..Default::default()
        };
        drawer.accept_listing(None, "/home".into(), vec![]);
        drawer.accept_listing(None, "/work".into(), vec![]);
        drawer.accept_listing(None, "/srv".into(), vec![]);
        let revision = drawer.listing_revision;
        assert_eq!(drawer.history_target(3, revision, Back), Some("/work"));
        assert_eq!(drawer.history_target(3, revision, Forward), None);
        assert_eq!(drawer.history_target(2, revision, Back), None);
        assert_eq!(drawer.history_target(3, revision - 1, Back), None);

        // Resolving/reading the target may still fail. Asking for it must
        // leave the current listing and the next Back destination intact.
        drawer.parsing = true;
        assert_eq!(drawer.history_target(3, revision, Back), None);
        drawer.parsing = false;
        assert_eq!(drawer.history_target(3, revision, Back), Some("/work"));
        assert_eq!(drawer.directory.as_deref(), Some("/srv"));
        drawer.accept_listing(Some(Back), "/work".into(), vec![]);
        drawer.accept_listing(None, "/work".into(), vec![]); // Refresh
        assert_eq!(drawer.history.target(Forward), Some("/srv"));
        assert_eq!(drawer.history.target(Back), Some("/home"));
        drawer.accept_listing(Some(Forward), "/srv".into(), vec![]);
        drawer.accept_listing(Some(Back), "/work".into(), vec![]);
        drawer.accept_listing(None, "/new".into(), vec![]);
        assert_eq!(drawer.history.target(Back), Some("/work"));
        assert_eq!(drawer.history.target(Forward), None);
        drawer.observe_connection(4);
        assert_eq!(drawer.history.target(Back), None);
        assert_eq!(drawer.history.target(Forward), None);
        assert_eq!(drawer.history.visited().next(), None);
    }

    #[test]
    fn drawer_reserves_file_rows_after_short_window_resizes() {
        // 982x551 device pixels on a 150% display was the failing layout.
        let short = DrawerLayout::for_window(982.0 / 1.5, 551.0 / 1.5);
        let remaining = 551.0 / 1.5 - 48.0 - 2.0 * PANEL_PADDING - short.actions_max_height;
        assert!(remaining >= 3.0 * 32.0);
        assert!(short.width < 360.0);
        let tall = DrawerLayout::for_window(1200.0, 900.0);
        assert!(tall.actions_max_height > 600.0);
        assert_eq!(tall.content_width(), 340.0);
        let tiny = DrawerLayout::for_window(480.0, 200.0);
        assert!(tiny.actions_max_height > 32.0);
        assert!(200.0 - 48.0 - 2.0 * PANEL_PADDING - tiny.actions_max_height >= 32.0);
    }

    #[test]
    fn shell_here_binds_to_the_displayed_listing_and_leaves_browsing_state_alone() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 3,
            following: true,
            ..Default::default()
        };
        assert!(drawer.shell_origin(17).is_none());
        let path = "/ops/shell's $(release);雪";
        drawer.accept_listing(None, path.into(), listing());
        drawer.set_filter("plain".into());
        drawer.set_page(1);
        let selected = drawer.page_entries().next().unwrap().name.clone();
        drawer.selected = Some(selected.clone());
        let target = drawer.shell_origin(17).unwrap();
        assert_eq!(
            target,
            directory_split::Origin::listing(17, 3, path, drawer.listing_revision)
        );
        assert_ne!(Some(&target), drawer.shell_origin(18).as_ref());
        assert!(drawer.following);
        assert_eq!(drawer.filter, "plain");
        assert_eq!(drawer.page, 1);
        assert_eq!(drawer.selected.as_ref(), Some(&selected));

        drawer.parsing = true;
        assert!(drawer.shell_origin(17).is_none());
        drawer.parsing = false;
        drawer.accept_listing(None, path.into(), vec![]);
        assert_ne!(drawer.shell_origin(17).unwrap(), target);
        drawer.open = false;
        assert!(drawer.shell_origin(17).is_none());
        drawer.open = true;
        drawer.observe_connection(4);
        assert!(drawer.shell_origin(17).is_none());
        drawer.accept_listing(None, path.into(), vec![]);
        assert_ne!(drawer.shell_origin(17).unwrap(), target);
        for invalid in [
            "relative",
            "//host/folder",
            "/tmp/../etc",
            "/tmp/line\nbreak",
        ] {
            drawer.accept_listing(None, invalid.into(), vec![]);
            assert!(drawer.shell_origin(17).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn filename_filter_searches_every_retained_page_in_order_and_clamps_pages() {
        let mut drawer = FileDrawer::default();
        drawer.accept_listing(None, "/tmp".into(), listing());
        let revision = drawer.listing_revision;
        drawer.set_page(2);
        drawer.set_filter(" [ÅNGSTRÖM] ".into());
        assert_eq!(drawer.page, 0);
        assert_eq!(drawer.matching_entries().len(), 39);
        assert_eq!(drawer.page_entries().count(), 32);
        assert_eq!(
            drawer.page_entries().last().unwrap().name,
            "62 [Ångström] 雪"
        );
        drawer.set_page(usize::MAX);
        assert_eq!(drawer.page, 1);
        assert_eq!(drawer.page_entries().count(), 7);
        assert_eq!(
            drawer.page_entries().next().unwrap().name,
            "64 [Ångström] 雪"
        );
        drawer.set_filter("[.*]".into());
        drawer.set_page(usize::MAX);
        assert_eq!(drawer.page, 0);
        assert_eq!(drawer.matching_entries().len(), 0);
        drawer.set_filter(String::new());
        assert!(drawer.matching_entries().eq(listing().iter()));
        assert_eq!(drawer.listing_revision, revision);
        assert!(!drawer.busy());
    }

    #[test]
    fn copy_path_uses_the_displayed_directory_and_literal_selected_name() {
        let mut drawer = FileDrawer {
            open: true,
            ..Default::default()
        };
        assert_eq!(drawer.path_to_copy(0, None), None);
        let name = "Å folder's [logs] $x";
        let kind = ListedKind::Known(EntryKind::Symlink);
        drawer.accept_listing(
            None,
            "/".into(),
            vec![Entry {
                name: name.into(),
                kind,
                mtime: None,
                size: None,
            }],
        );
        let revision = drawer.listing_revision;
        let listed = ListedEntry {
            parent: "/".into(),
            revision,
            name: name.into(),
            kind,
        };
        drawer.selected = Some(name.into());
        assert_eq!(drawer.path_to_copy(revision, None).as_deref(), Some("/"));
        assert_eq!(
            drawer.path_to_copy(revision, Some(&listed)),
            Some(format!("/{name}"))
        );
        let path = drawer.path_to_copy(revision, Some(&listed)).unwrap();
        let argument = w11term::ssh::posix_shell_path(&path).unwrap();
        assert_eq!(shlex::split(&argument), Some(vec![path.clone()]));
        let selected = DraftPaths::Selected(listed.clone());
        assert_eq!(
            drawer.draft_arguments(revision, &selected).unwrap(),
            argument
        );
        assert_eq!(
            drawer
                .draft_arguments(revision, &DraftPaths::Folder)
                .unwrap(),
            "/"
        );
        drawer.set_filter("other".into());
        assert!(drawer.draft_arguments(revision, &selected).is_err());
        assert!(drawer.path_to_copy(revision, Some(&listed)).is_none());
        drawer.accept_listing(None, "/new dir".into(), vec![]);
        assert!(
            drawer
                .draft_arguments(revision, &DraftPaths::Folder)
                .is_err()
        );
        assert!(drawer.path_to_copy(revision, None).is_none());
        assert_eq!(
            drawer
                .path_to_copy(drawer.listing_revision, None)
                .as_deref(),
            Some("/new dir")
        );
        drawer.open = false;
        assert!(drawer.path_to_copy(drawer.listing_revision, None).is_none());
    }

    #[test]
    fn filter_rejects_hidden_rows_and_invalidates_selected_actions() {
        let mut drawer = FileDrawer {
            open: true,
            ..Default::default()
        };
        drawer.accept_listing(None, "/tmp".into(), listing());
        let entry = ListedEntry {
            parent: "/tmp".into(),
            revision: drawer.listing_revision,
            name: "01 plain".into(),
            kind: ListedKind::Known(EntryKind::File),
        };
        drawer.selected = Some(entry.name.clone());
        drawer.set_filter("PLAIN".into());
        assert!(drawer.check_selected(&entry).is_ok());
        drawer.set_filter("雪".into());
        assert!(drawer.selected.is_none());
        assert!(!drawer.has_entry(&entry));
        assert!(drawer.selected_path(&entry).is_err());
        assert!(
            drawer
                .begin_edit(entry.parent.clone(), EditAction::Rename(entry.clone()))
                .is_err()
        );
        assert!(
            drawer
                .begin_edit(
                    entry.parent.clone(),
                    EditAction::Delete(FileTarget::Listed(entry.clone()), EntryKind::File)
                )
                .is_err()
        );
        drawer.set_filter("plain".into());
        assert!(drawer.has_entry(&entry));
        assert!(drawer.selected_path(&entry).is_err());
        drawer.set_page(1);
        assert!(!drawer.has_entry(&entry));
    }

    #[test]
    fn picker_reveal_never_requests_a_document_and_follow_preserves_its_mode() {
        assert!(
            PickerOpen::Reveal
                .request(|_| panic!("unexpected preview"))
                .is_none()
        );
        assert!(matches!(
            PickerOpen::Preview(LogStart::Follow).request(PreviewKind::Log),
            Some(DocumentRequest::Preview(PreviewKind::Log(LogStart::Follow)))
        ));
    }

    #[test]
    fn folder_history_restores_independent_views_against_current_entries() {
        use HistoryDirection::*;
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            ..Default::default()
        };
        files.accept_listing(None, "/logs".into(), listing());
        files.set_filter_fuzzy(true);
        files.set_filter("pln".into());
        files.set_page(1);
        files.selected = Some("75 plain".into());
        files.accept_listing(None, "/logs/old".into(), listing());
        assert!(files.filter.is_empty() && !files.filter_fuzzy && files.selected.is_none());
        files.set_filter("雪".into());
        files.set_page(1);
        files.accept_listing(None, "/logs".into(), listing());
        files.set_filter("01 plain".into());
        files.accept_listing(Some(Back), "/logs/old".into(), listing());
        assert_eq!(files.filter, "雪");
        assert_eq!(files.page, 1);
        assert!(!files.filter_fuzzy && files.selected.is_none());
        let mut shifted = listing();
        shifted.drain(..22);
        files.accept_listing(Some(Back), "/logs".into(), shifted);
        assert_eq!(files.filter, "pln");
        assert!(files.filter_fuzzy);
        assert_eq!(files.page, 0);
        assert_eq!(files.selected.as_deref(), Some("75 plain"));
        files.accept_listing(Some(Forward), "/logs/old".into(), Vec::new());
        assert_eq!(files.page, 0);
        assert_eq!(files.filter, "雪");
        files.accept_listing(Some(Forward), "/logs".into(), listing());
        assert_eq!(files.filter, "01 plain");
        assert!(files.selected.is_none());
    }

    #[test]
    fn jumping_to_a_repeated_folder_uses_its_exact_visit_and_keeps_intermediate_stops() {
        use HistoryDirection::*;
        let mut files = FileDrawer {
            open: true,
            generation: 5,
            ..Default::default()
        };
        files.accept_listing(None, "/srv".into(), listing());
        files.set_filter_fuzzy(true);
        files.set_filter("pln".into());
        files.set_page(1);
        files.selected = Some("75 plain".into());
        files.accept_listing(None, "/other".into(), listing());
        files.accept_listing(None, "/srv".into(), listing());
        files.set_filter("01 plain".into());
        files.selected = Some("01 plain".into());
        let old = files.listing_revision;
        let destinations = files.history.destinations(false);
        assert_eq!(destinations[1].0, "Back 2 · /srv · Fuzzy pln · Page 2");
        let jump = destinations[1].1;
        assert_eq!(files.history_target(5, old, jump), Some("/srv"));
        assert_eq!(files.history_target(6, old, jump), None);
        assert_eq!(files.history_target(5, old, Jump(2)), None);
        assert_eq!(files.history_target(5, old, Jump(usize::MAX)), None);
        files.accept_listing(Some(jump), "/srv".into(), listing());
        assert_eq!(files.selected.as_deref(), Some("75 plain"));
        assert_eq!(files.page, 1);
        assert!(files.filter_fuzzy);
        assert_eq!(files.history_target(5, old, jump), None);
        assert_eq!(files.history.target(Forward), Some("/other"));
        let destinations = files.history.destinations(true);
        assert_eq!(destinations[1].0, "Forward 2 · /srv · Filter 01 plain");
        files.accept_listing(Some(destinations[1].1), "/srv".into(), listing());
        assert_eq!(files.selected.as_deref(), Some("01 plain"));
        assert_eq!(files.filter, "01 plain");
        assert!(!files.filter_fuzzy);
        assert_eq!(files.history.target(Back), Some("/other"));
    }

    #[test]
    fn history_does_not_select_changed_kinds_or_carry_state_across_redirects() {
        use HistoryDirection::*;
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            ..Default::default()
        };
        files.accept_listing(None, "/first".into(), listing());
        files.set_filter("plain".into());
        files.selected = Some("01 plain".into());
        files.accept_listing(None, "/second".into(), listing());
        files.set_filter("雪".into());
        files.selected = Some("00 [Ångström] 雪".into());
        let mut changed = listing();
        changed[1].kind = ListedKind::Known(EntryKind::Directory);
        files.accept_listing(Some(Back), "/first".into(), changed);
        assert!(files.selected.is_none());
        assert_eq!(files.filter, "plain");
        files.accept_listing(Some(Forward), "/redirect".into(), listing());
        assert!(files.filter.is_empty() && files.selected.is_none());
        files.accept_listing(Some(Back), "/first".into(), listing());
        assert_eq!(files.filter, "plain");
        assert!(files.selected.is_none());
        files.observe_connection(8);
        assert!(files.filter.is_empty() && files.history.target(Forward).is_none());
    }

    #[test]
    fn explicit_refresh_follows_a_selection_and_clamps_the_page_after_removal() {
        let mut files = FileDrawer::default();
        files.accept_listing(None, "/logs".into(), listing());
        files.set_filter("pln".into());
        files.set_filter_fuzzy(true);
        files.set_page(1);
        files.selected = Some("71 plain".into());

        files.reveal = Some(RevealTarget::Navigation(FolderNavigation::Refresh));
        files.accept_listing(
            None,
            "/logs".into(),
            listing().into_iter().skip(30).collect(),
        );
        assert_eq!(files.filter, "pln");
        assert!(files.filter_fuzzy);
        assert_eq!(files.page, 0);
        assert_eq!(files.selected.as_deref(), Some("71 plain"));
        assert!(files.history.target(HistoryDirection::Back).is_none());

        files.reveal = Some(RevealTarget::Navigation(FolderNavigation::Refresh));
        files.accept_listing(None, "/logs".into(), listing());
        assert_eq!(files.page, 1);
        files.reveal = Some(RevealTarget::Navigation(FolderNavigation::Refresh));
        files.accept_listing(
            None,
            "/logs".into(),
            listing().into_iter().take(8).collect(),
        );
        assert_eq!(files.page, 0);
        assert!(files.selected.is_none());

        files.selected = Some("01 plain".into());
        files.reveal = Some(RevealTarget::Navigation(FolderNavigation::Refresh));
        files.accept_listing(None, "/redirect".into(), listing());
        assert!(files.filter.is_empty() && files.selected.is_none());
    }

    #[test]
    fn up_finds_the_actual_child_directory_only_in_its_canonical_parent() {
        for (from, to, is_directory, expected) in [
            ("/srv/71 plain", "/srv", true, true),
            ("/71 plain", "/", true, true),
            ("/srv/71 plain", "/srv", false, false),
            ("/srv/71 plain", "/elsewhere", true, false),
        ] {
            let mut files = FileDrawer::default();
            files.accept_listing(None, from.into(), listing());
            files.set_filter("雪".into());
            let mut parent = listing();
            if is_directory {
                parent[71].kind = ListedKind::Known(EntryKind::Directory);
            }
            files.reveal = Some(RevealTarget::Navigation(FolderNavigation::Up));
            files.accept_listing(None, to.into(), parent);
            assert!(files.filter.is_empty());
            assert_eq!(files.selected.as_deref(), expected.then_some("71 plain"));
            assert_eq!(files.page, if expected { 2 } else { 0 });
            files.accept_listing(Some(HistoryDirection::Back), from.into(), listing());
            assert_eq!(files.filter, "雪");
        }
    }

    #[test]
    fn filter_follows_canonical_directory_and_explicit_reveals_use_the_right_page() {
        let mut drawer = FileDrawer {
            open: true,
            ..Default::default()
        };
        drawer.accept_listing(None, "/tmp".into(), listing());
        drawer.set_filter("雪".into());
        drawer.reveal = Some(RevealTarget::Existing("70 [Ångström] 雪".into()));
        drawer.accept_listing(None, "/tmp".into(), listing());
        assert_eq!(drawer.filter, "雪");
        assert_eq!(drawer.page, 1);
        assert_eq!(drawer.selected.as_deref(), Some("70 [Ångström] 雪"));
        drawer.reveal = Some(RevealTarget::Changed(EntryChange::Rename {
            from: "old".into(),
            to: "65 plain".into(),
        }));
        drawer.accept_listing(None, "/tmp".into(), listing());
        assert!(drawer.filter.is_empty());
        assert_eq!(drawer.page, 2);
        assert_eq!(drawer.selected.as_deref(), Some("65 plain"));
        drawer.set_filter("plain".into());
        drawer.accept_listing(None, "/tmp/sub".into(), listing());
        assert!(drawer.filter.is_empty());
        assert!(drawer.selected.is_none());
        assert_eq!(drawer.page, 0);
        drawer.filter_input = Some(ElementRef::new());
        drawer.set_filter("snow".into());
        drawer.observe_connection(17);
        assert!(drawer.filter.is_empty());
        assert!(!drawer.filter_editing());
    }

    #[test]
    fn both_directory_read_steps_stay_bound_to_the_connection_that_supplied_the_path() {
        let path = "/srv/logs".to_owned();
        for request in [
            Operation::Realpath { path: path.clone() },
            Operation::Ls { path: path.clone() },
        ] {
            assert_eq!(request_generation(&request, 5), Some(5));
            assert_eq!(request_generation(&request, 0), None);
        }
        assert_eq!(
            request_generation(&Operation::ListMountedFolder { path }, 0),
            Some(0)
        );
    }

    #[test]
    fn follow_coalesces_reports_while_busy_and_ignores_stale_or_foreign_reports() {
        let mut drawer = FileDrawer {
            following: true,
            open: true,
            directory: Some("/a".into()),
            ..Default::default()
        };
        let report = |s: &str| Some(Arc::<str>::from(s));
        assert!(
            drawer
                .follow_target(&report("file://peer/a"), "peer")
                .is_none()
        );
        let serial = drawer.start_picker();
        assert!(
            drawer
                .follow_target(&report("file://peer/b"), "peer")
                .is_none()
        );
        assert!(drawer.finish_picker(serial));
        let latest = report("file://peer/c");
        assert_eq!(drawer.follow_target(&latest, "peer").as_deref(), Some("/c"));
        assert!(drawer.follow_target(&latest, "peer").is_none());
        assert!(
            drawer
                .follow_target(&report("file://other/d"), "peer")
                .is_none()
        );
        drawer.open = false;
        assert!(
            drawer
                .follow_target(&report("file://peer/z"), "peer")
                .is_none()
        );
        drawer.open = true;
        drawer.observe_connection(2);
        assert!(drawer.following);
        assert_eq!(drawer.follow_target(&latest, "peer").as_deref(), Some("/c"));
    }

    #[test]
    fn shell_directory_uses_only_an_absolute_path_on_this_ssh_host() {
        let path = |url| shell_directory(Some(url), "Host.Example");
        assert_eq!(
            path("file://HOST.EXAMPLE/home/%E6%97%A5%20A+B").as_deref(),
            Some("/home/日 A+B")
        );
        assert_eq!(path("file:///").as_deref(), Some("/"));
        assert_eq!(
            shell_directory(Some("file://[::1]/src"), "::1").as_deref(),
            Some("/src")
        );
        assert!(shell_directory(None, "host.example").is_none());
        for url in [
            "file://elsewhere/tmp",
            "file://localhost/tmp",
            "file://host.example:22/tmp",
            "file://user@host.example/tmp",
            "https://host.example/tmp",
            "file:relative",
            "file:////share",
            "file:///a/%2E%2e/b",
            "file:///%00",
            "file:///%7f",
            "file:///%2f",
            "file:///%5c",
            "file:///one?two",
            "file:///one#two",
            "file:///%",
            "file:///%FF",
        ] {
            assert!(path(url).is_none(), "{url}");
        }
    }

    #[test]
    fn iterm_report_preserves_posix_paths_when_opening_sftp() {
        let (writer, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), writer);
        term.enable_iterm_directory_reports("pilot", "host.example");
        term.advance_bytes(b"\x1b]1337;RemoteHost=pilot@host.example\x07");
        for path in ["/", "/C|/project", "/srv/100%2F;#雪", "/C:/a file?"] {
            term.advance_bytes(format!("\x1b]1337;CurrentDir={path}\x07"));
            let report = term.reported_current_dir().map(AsRef::as_ref);
            assert_eq!(
                shell_directory(report, "host.example").as_deref(),
                Some(path)
            );
        }
    }

    #[test]
    fn remote_paths_and_directory_types_use_sftp_semantics() {
        let listing = json!({"entries":[
            {"filename":"link", "attrs":{"permissions": 0o120777}}, {"filename":".", "attrs":{}},
            {"filename":"folder", "attrs":{"permissions":0o040755}}, {"filename":"file", "attrs":{"permissions":0o100644}},
        ]});
        let entries = directory_entries(&listing, SortOrder::Name).unwrap();
        assert_eq!(
            (&*entries[0].name, entries[0].kind),
            ("folder", ListedKind::Known(EntryKind::Directory))
        );
        assert_eq!(entries[1].kind, ListedKind::Known(EntryKind::File));
        assert_eq!(entries[2].kind, ListedKind::Known(EntryKind::Symlink));
        assert_eq!(remote_child("/", "résumé.txt").unwrap(), "/résumé.txt");
        assert_eq!(remote_child("/home/user/", "a").unwrap(), "/home/user/a");
        for invalid in ["", ".", "..", "a/b", "bad\0name"] {
            assert!(remote_child("/", invalid).is_err());
        }
    }

    #[test]
    fn new_folder_is_one_remote_component_and_preserves_unicode_and_spaces() {
        assert_eq!(
            entry_path("/work/", " Résumé 2026 ").unwrap(),
            "/work/ Résumé 2026 "
        );
        for name in [
            "",
            " \t ",
            ".",
            "..",
            "a/b",
            "/abs",
            r"a\b",
            r"..\escape",
            "bad\0name",
            "line\nbreak",
        ] {
            assert!(entry_path("/work", name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn open_log_uses_a_fixed_folder_and_literal_filename() {
        assert_eq!(document_path("/first.log", None).unwrap(), "/first.log");
        let name = "night shift [1] 雪 $HOME.log";
        assert_eq!(
            document_path(name, Some("/var/log/")).unwrap(),
            format!("/var/log/{name}")
        );
        assert_eq!(
            document_path("../a.log", Some("/var")).unwrap(),
            "/var/../a.log"
        );
        assert_eq!(document_path("/a.log", Some("/var")).unwrap(), "/a.log");
        assert!(document_path("a.log", None).is_err());
        for invalid in [
            "",
            ".",
            "..",
            "a/.",
            "/",
            "/var/log/",
            "/a//file",
            "a\nb/log",
            "a\\b/log",
            "f\0",
        ] {
            assert!(document_path(invalid, Some("/var")).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn log_dialog_accepts_only_positive_decimal_line_numbers_or_no_number() {
        assert_eq!(document_line_number(" ").unwrap(), None);
        assert_eq!(
            document_line_number(" 011 ").unwrap(),
            NonZeroUsize::new(11)
        );
        for invalid in ["0", "-1", "+1", "11:1", "1.0", "18446744073709551616"] {
            assert!(document_line_number(invalid).is_err(), "{invalid}");
        }
        assert_eq!(document_path("/srv/log:12", None).unwrap(), "/srv/log:12");
    }

    #[test]
    fn source_position_fields_require_positive_decimal_numbers() {
        assert_eq!(document_position(" ").unwrap(), None);
        for (text, expected) in [("42", "42"), (" 0042:03 ", "42:3")] {
            assert_eq!(
                document_position(text).unwrap().unwrap().to_string(),
                expected
            );
        }
        for invalid in [
            "+1:2",
            "-4:5",
            ":3",
            "3:",
            "3:0",
            "0:3",
            "1: 2",
            "4:2:1",
            "1:999999999999999999999",
        ] {
            assert!(document_position(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn pasted_source_locations_are_explicit_and_leave_the_review_editable() {
        for view in [DocumentView::File, DocumentView::Log] {
            let mut files = FileDrawer::default();
            files.show_entry_dialog(
                None,
                EditAction::OpenFile {
                    view,
                    revision: 0,
                    base: Some("/home".into()),
                    line: String::new(),
                },
            );
            let draft = files.dialog.as_mut().unwrap();
            for (input, path, line, column) in [
                (
                    "/srv/night shift/雪.log:42",
                    "/srv/night shift/雪.log",
                    42,
                    0,
                ),
                ("src/lib.rs:12:2", "src/lib.rs", 12, 2),
                ("README:8", "README", 8, 0),
                ("README:8:12", "README", 8, 12),
                ("./foo=a:6", "./foo=a", 6, 0),
                ("src/test.cs(23,4)", "src/test.cs", 23, 4),
                (
                    r#"File "src/task runner.py", line 7, in main"#,
                    "src/task runner.py",
                    7,
                    0,
                ),
            ] {
                draft.name = input.to_owned();
                assert_eq!(
                    draft.suggested_location(),
                    Some((
                        path,
                        SourcePosition {
                            line: NonZeroUsize::new(line).unwrap(),
                            column: if view == DocumentView::File {
                                NonZeroUsize::new(column)
                            } else {
                                None
                            },
                        }
                    ))
                );
            }
            for input in [
                "/var/log:0",
                "/a:18446744073709551616",
                "/tmp/:2",
                "a\nb:4",
                "https://host/a:7",
                "~/x:7",
                "/etc/hosts",
                "/tmp:",
            ] {
                draft.name = input.into();
                assert_eq!(draft.suggested_location(), None, "{input}");
            }
            draft.name = "/srv/log:12".into();
            assert_eq!(draft.destination().unwrap(), "/srv/log:12");
            draft.use_source_location("/srv/log:11");
            assert_eq!(draft.name, "/srv/log:12");
            draft.use_source_location("/srv/log:12");
            assert_eq!(draft.destination().unwrap(), "/srv/log");
            assert!(matches!(&draft.action, EditAction::OpenFile { line, .. } if line == "12"));
            draft.name = "/srv/new:13".into();
            draft.use_source_location("/srv/new:13");
            assert_eq!(draft.name, "/srv/new:13");
        }
    }

    #[test]
    fn file_preview_ignores_hidden_line_numbers_only_for_supported_images() {
        let file = DocumentView::File;
        let line = NonZeroUsize::new(5).map(SourcePosition::from);
        for name in ["chart.PNG", "/tmp/二.jpg", "a b.Jpeg", "/tmp/test.GIF"] {
            assert_eq!(file.preview(name, line), PreviewKind::Image);
            assert_eq!(file.parse_position(name, "0").unwrap(), None);
            assert_eq!(
                DocumentView::Log.preview(name, line),
                PreviewKind::Log(LogStart::Page(NonZeroUsize::new(5)))
            );
            assert!(DocumentView::Log.parse_position(name, "0").is_err());
        }
        for name in ["chart.PNG.txt", "/tmp.jpg/log", "image.svg", "foo"] {
            assert_eq!(file.preview(name, line), PreviewKind::Text(line));
            assert!(file.parse_position(name, "0").is_err());
        }
    }

    #[test]
    fn open_document_from_terminal_can_cancel_and_rejects_a_changed_listing() {
        for view in [DocumentView::File, DocumentView::Log] {
            let mut drawer = FileDrawer::default();
            let start = |drawer: &mut FileDrawer| {
                drawer.show_entry_dialog(
                    drawer.directory.clone(),
                    EditAction::OpenFile {
                        view,
                        revision: drawer.listing_revision,
                        base: Some("/tmp".into()),
                        line: String::new(),
                    },
                );
                drawer.dialog.as_mut().unwrap().name = "server.log".into();
                drawer.dialog_serial
            };
            let cancel = start(&mut drawer);
            assert!(
                drawer
                    .finish_edit(cancel, ContentDialogResult::None)
                    .unwrap()
                    .is_none()
            );
            assert!(!drawer.open && drawer.dialog.is_none() && !drawer.busy());
            let serial = start(&mut drawer);
            assert!(
                drawer
                    .finish_edit(cancel, ContentDialogResult::Primary)
                    .unwrap()
                    .is_none()
            );
            let (_, path) = drawer
                .finish_edit(serial, ContentDialogResult::Primary)
                .unwrap()
                .unwrap();
            assert_eq!(path, "/tmp/server.log");
            drawer.open = true;
            drawer.accept_listing(None, "/tmp".into(), listing());
            let serial = start(&mut drawer);
            drawer.accept_listing(None, "/tmp".into(), listing());
            assert!(
                drawer
                    .finish_edit(serial, ContentDialogResult::Primary)
                    .is_err()
            );
        }
    }

    #[test]
    fn comparison_folder_paths_keep_the_reviewed_scan_root() {
        for (input, base, expected) in [
            ("/", None, "/"),
            ("/work/雪 $HOME/", None, "/work/雪 $HOME"),
            ("local dir", Some("/srv/"), "/srv/local dir"),
            ("local dir/", Some("/"), "/local dir"),
        ] {
            assert_eq!(comparison_folder_path(input, base).unwrap(), expected);
            check_comparison_directory(expected, expected).unwrap();
        }
        for invalid in [
            "",
            " ",
            "/../",
            "team/./src",
            "//",
            "/a//b",
            "\\root",
            "a\nb",
        ] {
            assert!(comparison_folder_path(invalid, Some("/home")).is_err());
        }
        assert!(comparison_folder_path("src", None).is_err());
        check_comparison_directory("/data", "/data/").unwrap();
        assert!(check_comparison_directory("/data", "/somewhere/else").is_err());
    }

    #[test]
    fn comparison_folder_dialog_allows_a_closed_drawer_but_rejects_a_changed_directory() {
        let mut drawer = FileDrawer {
            generation: 4,
            ..Default::default()
        };
        for changed in [false, true] {
            drawer.show_entry_dialog(
                None,
                EditAction::CompareFolder {
                    revision: drawer.listing_revision,
                    expected: Weak::new(),
                    base: Some("/work".into()),
                },
            );
            drawer.dialog.as_mut().unwrap().name = "team".into();
            if changed {
                drawer.listing_revision += 1;
            }
            let result = drawer.finish_edit(drawer.dialog_serial, ContentDialogResult::Primary);
            if changed {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap().unwrap().1, "/work/team");
            }
        }
    }

    #[test]
    fn go_to_folder_uses_literal_paths_and_leaves_resolution_to_sftp() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 4,
            ..Default::default()
        };
        drawer.accept_listing(None, "/work/チーム".into(), listing());
        drawer.set_filter("plain".into());
        drawer.set_page(1);
        let selected = drawer.page_entries().next().unwrap().name.clone();
        drawer.selected = Some(selected.clone());
        let revision = drawer.listing_revision;
        drawer.begin_go_to_folder(revision - 1);
        assert!(drawer.dialog.is_none());
        for (entered, expected) in [
            ("/absolute/雪 $HOME/", "/absolute/雪 $HOME/"),
            ("//path//as/typed", "//path//as/typed"),
            ("../a/./b", "/work/チーム/../a/./b"),
            (" spaced ", "/work/チーム/ spaced "),
            ("~/$(cmd);*\\name", "/work/チーム/~/$(cmd);*\\name"),
            (".", "/work/チーム/."),
        ] {
            drawer.begin_go_to_folder(revision);
            drawer.dialog.as_mut().unwrap().name = entered.into();
            let (_, path) = drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .unwrap()
                .unwrap();
            assert_eq!(path, expected);
            assert_eq!(drawer.directory.as_deref(), Some("/work/チーム"));
            assert_eq!(drawer.listing_revision, revision);
            assert_eq!(drawer.selected.as_ref(), Some(&selected));
            assert_eq!(drawer.filter, "plain");
            assert_eq!(drawer.page, 1);
        }
        drawer.directory = Some("/".into());
        drawer.begin_go_to_folder(revision);
        drawer.dialog.as_mut().unwrap().name = "entry".into();
        assert_eq!(
            drawer.dialog.as_ref().unwrap().destination().unwrap(),
            "/entry"
        );
    }

    #[test]
    fn go_to_folder_recovers_an_unlisted_home_and_rejects_stale_dialogs() {
        let mut drawer = FileDrawer {
            open: true,
            ..Default::default()
        };
        drawer.begin_go_to_folder(0);
        assert!(drawer.dialog.is_none());
        drawer.observe_connection(1);
        drawer.begin_go_to_folder(0);
        let dialog = drawer.dialog.as_mut().unwrap();
        assert!(dialog.destination().is_err());
        dialog.name = "/bad\0path".into();
        assert!(dialog.destination().is_err());
        dialog.name = "../relative".into();
        assert!(dialog.destination().is_err());
        dialog.name = "/recovery".into();
        assert_eq!(dialog.destination().unwrap(), "/recovery");
        let cancelled = dialog.serial;
        assert!(
            drawer
                .finish_edit(cancelled, ContentDialogResult::None)
                .unwrap()
                .is_none()
        );
        drawer.begin_go_to_folder(0);
        assert!(
            drawer
                .finish_edit(cancelled, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        drawer.dialog.as_mut().unwrap().name = "/recovery".into();
        let (_, path) = drawer
            .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(path, "/recovery");
        drawer.accept_listing(None, path, listing());
        let revision = drawer.listing_revision;
        drawer.begin_go_to_folder(revision);
        drawer.dialog.as_mut().unwrap().name = ".".into();
        drawer.accept_listing(None, "/recovery".into(), Vec::new());
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .is_err()
        );
        drawer.begin_go_to_folder(drawer.listing_revision);
        let obsolete = drawer.dialog_serial;
        drawer.observe_connection(2);
        assert!(
            drawer
                .finish_edit(obsolete, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        assert!(drawer.directory.is_none());
    }

    #[test]
    fn folder_dialog_captures_parent_and_defers_follow_until_its_own_completion() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 4,
            following: true,
            directory: Some("/work".into()),
            ..Default::default()
        };
        assert!(
            drawer
                .begin_edit("/obsolete".into(), EditAction::Create)
                .is_err()
        );
        drawer
            .begin_edit("/work".into(), EditAction::Create)
            .unwrap();
        let first = drawer.dialog_serial;
        let changed = Some(Arc::from("file://server/new"));
        assert!(drawer.follow_target(&changed, "server").is_none());
        drawer.cancel_entry_dialog();
        drawer
            .begin_edit("/work".into(), EditAction::Create)
            .unwrap();
        let current = drawer.dialog_serial;
        drawer.dialog.as_mut().unwrap().name = "prepared".into();
        assert!(
            drawer
                .finish_edit(first, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        assert!(drawer.entry_dialog_open());
        let (dialog, path) = drawer
            .finish_edit(current, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(
            (dialog.parent.as_deref(), &*dialog.name, &*path),
            (Some("/work"), "prepared", "/work/prepared")
        );
        assert!(
            drawer
                .finish_edit(current, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            drawer.follow_target(&changed, "server").as_deref(),
            Some("/new")
        );
        drawer
            .begin_edit("/work".into(), EditAction::Create)
            .unwrap();
        drawer.directory = Some("/other".into());
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .is_err()
        );
        drawer
            .begin_edit("/other".into(), EditAction::Create)
            .unwrap();
        drawer.observe_connection(5);
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        assert!(drawer.directory.is_none());
    }

    #[test]
    fn move_dialog_resolves_relative_paths_and_expires_with_the_source_listing() {
        let source = ListedEntry {
            parent: "/work".into(),
            revision: 1,
            name: "file".into(),
            kind: ListedKind::Missing,
        };
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            directory: Some(source.parent.clone()),
            listing_revision: source.revision,
            entries: vec![Entry {
                name: source.name.clone(),
                kind: source.kind,
                mtime: None,
                size: None,
            }],
            selected: Some(source.name.clone()),
            ..Default::default()
        };
        let target = FileTarget::Listed(source);
        drawer.begin_move_entry(target.clone()).unwrap();
        let dialog = drawer.dialog.as_mut().unwrap();
        for bad in ["", "/work/", "bad\\name", "line\nfeed"] {
            dialog.name = bad.into();
            assert!(dialog.destination().is_err(), "{bad:?}");
        }
        dialog.name = "/".into();
        assert_eq!(dialog.destination().unwrap(), "/");
        dialog.name = "another folder/".into();
        let (dialog, path) = drawer
            .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(path, "/work/another folder");
        assert!(matches!(dialog.action, EditAction::Move(_, None)));
        drawer.begin_move_entry(target).unwrap();
        drawer.dialog.as_mut().unwrap().name = "/archive".into();
        drawer.listing_revision += 1;
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .is_err()
        );
    }

    #[test]
    fn duplicate_review_suggests_a_sibling_and_expires_with_the_source() {
        assert_eq!(suggested_duplicate_name("report.txt"), "report copy.txt");
        assert_eq!(suggested_duplicate_name(".env"), ".env copy");

        let source = ListedEntry {
            parent: "/work".into(),
            revision: 1,
            name: "report.txt".into(),
            kind: ListedKind::Known(EntryKind::File),
        };
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            directory: Some(source.parent.clone()),
            listing_revision: source.revision,
            entries: vec![Entry {
                name: source.name.clone(),
                kind: source.kind,
                mtime: None,
                size: None,
            }],
            selected: Some(source.name.clone()),
            ..Default::default()
        };
        let begin = |drawer: &mut FileDrawer| {
            drawer.begin_copy_entry(FileTarget::Listed(source.clone()), CopyFileMode::Duplicate)
        };
        begin(&mut drawer).unwrap();
        let dialog = drawer.dialog.as_mut().unwrap();
        assert_eq!(dialog.name, "report copy.txt");
        assert!(!dialog.action.uses_folder_picker());
        for bad in ["report.txt", "", "../escape", "another/folder", "bad\\name"] {
            dialog.name = bad.into();
            assert!(dialog.destination().is_err(), "{bad:?}");
        }
        dialog.name = "$literal report 雪.txt".into();
        let (_, destination) = drawer
            .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(destination, "/work/$literal report 雪.txt");

        begin(&mut drawer).unwrap();
        drawer.listing_revision += 1;
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .is_err()
        );
    }

    #[test]
    fn rename_is_bound_to_the_listed_source_until_confirmed() {
        let source = ListedEntry {
            parent: "/work".into(),
            revision: 1,
            name: "alias".into(),
            kind: ListedKind::Known(EntryKind::Symlink),
        };
        let mut drawer = FileDrawer {
            open: true,
            following: true,
            directory: Some(source.parent.clone()),
            listing_revision: source.revision,
            entries: vec![Entry {
                name: source.name.clone(),
                kind: source.kind,
                mtime: None,
                size: None,
            }],
            selected: Some(source.name.clone()),
            ..Default::default()
        };
        let begin = |drawer: &mut FileDrawer| {
            drawer.begin_edit(source.parent.clone(), EditAction::Rename(source.clone()))
        };
        begin(&mut drawer).unwrap();
        assert_eq!(drawer.dialog.as_ref().unwrap().name, source.name);
        assert!(drawer.dialog.as_ref().unwrap().destination().is_err()); // unchanged
        assert!(
            drawer
                .follow_target(&Some(Arc::from("file://host/elsewhere")), "host")
                .is_none()
        );
        drawer.dialog.as_mut().unwrap().name = "new name 雪".into();
        let old = drawer.dialog_serial;
        assert!(
            drawer
                .finish_edit(old, ContentDialogResult::None)
                .unwrap()
                .is_none()
        );
        begin(&mut drawer).unwrap();
        let current = drawer.dialog_serial;
        assert!(
            drawer
                .finish_edit(old, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        drawer.dialog.as_mut().unwrap().name = "new name 雪".into();
        let (dialog, path) = drawer
            .finish_edit(current, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(path, "/work/new name 雪");
        assert_eq!(dialog.action.original().unwrap().name, "alias");
        assert!(
            drawer
                .finish_edit(current, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );

        begin(&mut drawer).unwrap();
        drawer.dialog.as_mut().unwrap().name = "new".into();
        drawer.listing_revision += 1; // same parent and filename in a replacement listing
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .is_err()
        );
        assert!(begin(&mut drawer).is_err());
        drawer.listing_revision = source.revision;
        drawer.selected = None;
        assert!(begin(&mut drawer).is_err());
        drawer.selected = Some(source.name.clone());
        begin(&mut drawer).unwrap();
        drawer.observe_connection(2);
        assert!(
            drawer
                .finish_edit(current, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        assert!(begin(&mut drawer).is_err());
    }

    #[test]
    fn rename_preserves_a_known_result_while_the_connection_changes() {
        let change = EntryChange::Rename {
            from: "old".into(),
            to: "new".into(),
        };
        let (pending, mut reply) = oneshot::channel();
        assert!(change_reconnect_status(&change, &mut reply).contains("outcome is unknown"));
        pending.send(Ok(json!({}))).unwrap();
        assert!(change_reconnect_status(&change, &mut reply).starts_with("Renamed old to new"));
        let (pending, mut reply) = oneshot::channel();
        pending
            .send(Err("outcome unknown; refresh".into()))
            .unwrap();
        assert_eq!(
            change_reconnect_status(&change, &mut reply),
            "Rename old to new: outcome unknown; refresh"
        );
        let (pending, mut reply) = oneshot::channel();
        drop(pending);
        assert!(
            change_reconnect_status(&change, &mut reply)
                .contains("before rename of old to new started")
        );
        let mut drawer = FileDrawer {
            reveal: Some(RevealTarget::Changed(change)),
            ..Default::default()
        };
        drawer.observe_connection(2);
        assert!(
            drawer
                .status
                .starts_with("Renamed old to new before SSH reconnected")
        );
    }

    #[test]
    fn deletion_requires_a_canonical_parent_and_a_single_safe_name() {
        for parent in [
            "",
            ".",
            "relative",
            "//server/share",
            "/one/../two",
            "/one/./two",
            "/one//two",
            "/bad\npath",
            r"/one\two",
        ] {
            assert!(delete_path(parent, "child").is_err(), "{parent:?}");
        }
        for name in [".", "..", "one/two", r"..\outside", "bad\0name"] {
            assert!(delete_path("/home/user", name).is_err(), "{name:?}");
        }
        assert_eq!(delete_path("/", "entry").unwrap(), "/entry");
        assert_eq!(
            delete_path("/work 雪", "résumé").unwrap(),
            "/work 雪/résumé"
        );
    }

    #[test]
    fn deletion_resolves_only_identified_types_for_the_same_selected_entry() {
        let attrs = |mode| json!({"permissions": mode});
        for (mode, expected) in [
            (None, ListedKind::Missing),
            (Some(0o644), ListedKind::Missing),
            (Some(0o010600), ListedKind::Unsupported),
            (Some(0o100600), ListedKind::Known(EntryKind::File)),
            (Some(0o040700), ListedKind::Known(EntryKind::Directory)),
            (Some(0o120777), ListedKind::Known(EntryKind::Symlink)),
        ] {
            assert_eq!(ListedKind::from_attrs(&attrs(mode)), expected);
        }
        let entry = ListedEntry {
            parent: "/work".into(),
            name: "unknown".into(),
            kind: ListedKind::Missing,
            revision: 3,
        };
        let mut drawer = FileDrawer {
            open: true,
            directory: Some(entry.parent.clone()),
            generation: 2,
            listing_revision: entry.revision,
            selected: Some(entry.name.clone()),
            entries: vec![Entry {
                name: entry.name.clone(),
                kind: entry.kind,
                mtime: None,
                size: None,
            }],
            ..Default::default()
        };
        for unsupported in [None, Some(0o644), Some(0o060640)] {
            assert!(
                drawer
                    .confirm_identified(entry.clone(), &attrs(unsupported))
                    .is_err()
            );
            assert!(!drawer.entry_dialog_open());
        }
        let link = attrs(Some(0o120777));
        drawer.listing_revision += 1;
        assert!(drawer.confirm_identified(entry.clone(), &link).is_err());
        drawer.listing_revision = entry.revision;
        drawer.selected = None;
        assert!(drawer.confirm_identified(entry.clone(), &link).is_err());
        drawer.selected = Some(entry.name.clone());
        drawer.confirm_identified(entry.clone(), &link).unwrap();
        let old = drawer.dialog_serial;
        drawer.cancel_entry_dialog();
        drawer.confirm_identified(entry.clone(), &link).unwrap();
        assert!(
            drawer
                .finish_edit(old, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
        let serial = drawer.dialog_serial;
        drawer.selected = None;
        assert!(
            drawer
                .finish_edit(serial, ContentDialogResult::Primary)
                .is_err()
        );
        drawer.selected = Some(entry.name.clone());
        drawer.confirm_identified(entry.clone(), &link).unwrap();
        let (dialog, path) = drawer
            .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
            .unwrap()
            .unwrap();
        assert_eq!(path, "/work/unknown");
        assert!(matches!(
            dialog.action,
            EditAction::Delete(_, EntryKind::Symlink)
        ));
        assert!(
            drawer
                .finish_edit(drawer.dialog_serial, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );

        drawer.confirm_identified(entry, &link).unwrap();
        let serial = drawer.dialog_serial;
        drawer.observe_connection(3);
        assert!(
            drawer
                .finish_edit(serial, ContentDialogResult::Primary)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn completed_deletion_leaves_a_replacement_unselected_and_preserves_success() {
        let change = EntryChange::Delete("alias".into());
        let mut drawer = FileDrawer {
            status: change.completed(),
            reveal: Some(RevealTarget::Changed(change)),
            selected: Some("alias".into()),
            listing_revision: 3,
            page: 1,
            ..Default::default()
        };
        drawer.accept_listing(
            None,
            "/work".into(),
            vec![Entry {
                name: "alias".into(),
                kind: ListedKind::Known(EntryKind::File),
                mtime: None,
                size: None,
            }],
        );
        assert_eq!(drawer.status, "Deleted alias");
        assert_eq!(drawer.selected, None);
        assert!(drawer.reveal.is_none());
        assert_eq!(drawer.page, 0);
        assert_eq!(drawer.listing_revision, 4);
    }

    #[test]
    fn cancel_targets_one_transfer_and_discards_its_remaining_upload_queue() {
        let id = TransferId {
            pane: 4,
            generation: 2,
            serial: 7,
        };
        let active = ActiveTransfer {
            id,
            cancel: TransferCancel::default(),
            progress: watch::channel(TransferProgress::default()).1,
        };
        let worker = active.cancel.clone();
        let mut queue = TransferQueue::files(
            vec![r"C:\second.txt".into(), r"C:\third.txt".into()],
            "/",
            false,
            false,
            false,
            id,
        )
        .unwrap();
        for stale in [
            TransferId { pane: 5, ..id },
            TransferId {
                generation: 1,
                ..id
            },
            TransferId { serial: 6, ..id },
        ] {
            assert!(!active.cancel(stale, &mut queue));
            assert_eq!(queue.remaining.len(), 2);
            assert!(!worker.is_cancelled());
        }
        assert!(active.cancel(id, &mut queue));
        assert!(queue.remaining.is_empty());
        assert!(worker.is_cancelled());
        assert!(!active.cancel(id, &mut queue));
    }

    #[test]
    fn transfer_status_respects_completion_cancellation_and_uncertain_remote_results() {
        let upload = TransferFile::Upload {
            name: "large.bin".into(),
            remote: "/srv/uploads/large.bin".into(),
            local: r"C:\upload\large.bin".into(),
            atomic: false,
        };
        let download = TransferFile::Download {
            remote: "/large.bin".into(),
            resume: false,
            local: r"C:\download\large.bin".into(),
        };
        let complete = json!({"bytes_transferred": 128});
        let cancelled = json!({"cancelled": true, "remote": "/srv/uploads/large.bin", "bytes_transferred": 64, "remote_may_be_partial": true});
        let unopened = json!({"cancelled": true, "remote": "/srv/uploads/large.bin", "bytes_transferred": 0, "remote_may_be_partial": false});
        assert_eq!(upload.outcome(&complete), "Uploaded large.bin (128 bytes)");
        assert_eq!(
            download.outcome(&complete),
            "Downloaded /large.bin (128 bytes)"
        );
        assert!(upload.outcome(&cancelled).contains("64 bytes acknowledged"));
        assert!(
            upload
                .outcome(&cancelled)
                .contains("remote file may be incomplete")
        );
        assert!(
            upload
                .outcome(&unopened)
                .contains("before opening the remote file")
        );
        let message = download.outcome(&cancelled);
        assert!(message.contains("64 bytes written to the temporary file"));

        let (worker, mut reply) = oneshot::channel();
        let (interrupted, saved, outcome) =
            upload.reconnect_status(&mut reply, 32, &mut TransferQueue::default());
        assert!(saved.saved.is_none());
        assert_eq!(
            saved.details.unwrap().stopped.as_ref().unwrap().outcome,
            TransferOutcome::Interrupted
        );
        assert_eq!(outcome, TransferOutcome::Interrupted);
        assert!(interrupted.contains("/srv/uploads/large.bin"));
        assert!(interrupted.contains("at least 32 bytes acknowledged"));
        assert!(interrupted.contains("remote file may be incomplete"));
        worker.send(Ok(cancelled)).unwrap();
        assert!(
            upload
                .reconnect_status(&mut reply, 32, &mut TransferQueue::default())
                .0
                .starts_with("Cancelled upload of /srv/uploads/large.bin (64 bytes acknowledged)")
        );
        let (worker, mut reply) = oneshot::channel();
        worker
            .send(Err("WRITE timed out; outcome is unknown".into()))
            .unwrap();
        let (status, finished, outcome) =
            upload.reconnect_status(&mut reply, 32, &mut TransferQueue::default());
        assert_eq!(status, "WRITE timed out; outcome is unknown");
        assert!(finished.saved.is_none());
        assert_eq!(outcome, TransferOutcome::Failed);
        let (worker, mut reply) = oneshot::channel();
        worker.send(Ok(complete)).unwrap();
        let (status, saved, outcome) =
            download.reconnect_status(&mut reply, 64, &mut TransferQueue::default());
        assert!(status.starts_with("Downloaded /large.bin (128 bytes)"));
        assert_eq!(saved.saved, download.downloaded_item());
        assert_eq!(outcome, TransferOutcome::Completed);
    }

    #[test]
    fn folder_reconnect_status_keeps_success_failure_and_unknown_outcomes_distinct() {
        let change = EntryChange::CreateFolder("test".into());
        let (pending, mut reply) = oneshot::channel();
        assert!(change_reconnect_status(&change, &mut reply).contains("outcome is unknown"));
        pending.send(Ok(json!({}))).unwrap();
        assert!(change_reconnect_status(&change, &mut reply).starts_with("Created folder test"));
        let (pending, mut reply) = oneshot::channel();
        pending.send(Err("permission denied".into())).unwrap();
        assert_eq!(
            change_reconnect_status(&change, &mut reply),
            "Could not create folder test: permission denied"
        );
        let (pending, mut reply) = oneshot::channel();
        drop(pending);
        assert!(
            change_reconnect_status(&change, &mut reply)
                .contains("before creation of test started")
        );
    }

    #[test]
    fn picker_never_seeds_a_windows_path_from_a_remote_filename() {
        for remote in [
            "/home/u/C:\\docs\\memo",
            "/tmp/NUL.txt",
            "/tmp/COM¹.bin",
            "/tmp/..",
            "/tmp/file:stream",
            "/tmp/ ",
        ] {
            assert_eq!(dialog_filename(remote), "download");
        }
        assert_eq!(dialog_filename("/srv/reports/report 1.txt"), "report 1.txt");
    }

    #[test]
    fn folder_upload_uses_the_selected_local_basename_and_original_remote_directory() {
        let mut drawer = FileDrawer {
            open: true,
            directory: Some("/srv/logs".into()),
            replace: true,
            ..Default::default()
        };
        let picker = TransferPicker::UploadFolder("/srv/logs".into());
        assert!(matches!(
            picker.purpose(&drawer),
            Ok(file_picker::Purpose::UploadFolder)
        ));
        let local = PathBuf::from(r"C:\archive\run 4 [雪]");
        let (operation, transfer) = drawer
            .prepare_folder_upload("/srv/logs", local.clone())
            .unwrap();
        assert_eq!(request_generation(&operation, 7), Some(7));
        assert!(
            matches!(operation, Operation::PutDir { local: source, remote, .. }
            if source == local && remote == "/srv/logs/run 4 [雪]")
        );
        assert_eq!(drawer.status, "Uploading folder /srv/logs/run 4 [雪]…");
        assert_eq!(
            transfer.outcome(&json!({"files":2,"directories":3,"bytes_transferred":7,"skipped":1})),
            "Uploaded folder /srv/logs/run 4 [雪] (2 files, 3 folders, 7 bytes, 1 skipped)."
        );
        for invalid in [r"C:\", r"\\server\share", r"relative\dir", "C:\\bad\nname"] {
            assert!(
                drawer
                    .prepare_folder_upload("/srv/logs", invalid.into())
                    .is_err(),
                "{invalid}"
            );
        }
        drawer.directory = Some("/other".into());
        assert!(picker.purpose(&drawer).is_err());
        assert!(drawer.prepare_folder_upload("/srv/logs", local).is_err());
    }

    #[test]
    fn folder_upload_reports_its_destination_and_distinguishes_partial_remote_trees() {
        let folder = TransferFile::UploadFolder {
            remote: "/reports/run".into(),
            local: r"C:\reports\run".into(),
        };
        let partial = json!({
            "cancelled": true,
            "remote_may_be_partial": true,
            "resolved_remote": "/archived/run",
            "files": 3,
            "bytes_transferred": 42,
        });
        let message = folder.outcome(&partial);
        assert!(message.contains(
            "Cancelled upload of /archived/run (3 files completed, 42 bytes acknowledged)"
        ));
        assert!(message.contains("remote folder may be incomplete"));
        let before_mkdir =
            json!({"cancelled":true,"remote_may_be_partial":false,"files":0,"bytes_transferred":0});
        assert!(
            folder
                .outcome(&before_mkdir)
                .contains("remote folder was not created")
        );
        let (worker, mut reply) = oneshot::channel();
        let (interrupted, _, _) =
            folder.reconnect_status(&mut reply, 42, &mut TransferQueue::default());
        assert!(interrupted.contains("/reports/run"));
        assert!(interrupted.contains("at least 42 bytes acknowledged"));
        assert!(interrupted.contains("remote folder may be incomplete"));
        worker.send(Err("Permission denied".into())).unwrap();
        let (status, finished, outcome) =
            folder.reconnect_status(&mut reply, 0, &mut TransferQueue::default());
        assert_eq!(
            status,
            "Could not upload folder /reports/run: Permission denied"
        );
        assert!(finished.saved.is_none());
        assert_eq!(outcome, TransferOutcome::Failed);
    }

    #[test]
    fn download_picker_joins_only_a_current_directory_basename_to_the_chosen_parent() {
        let mut drawer = FileDrawer {
            open: true,
            replace: true,
            ..Default::default()
        };
        let destination = PathBuf::from(r"C:\chosen");
        let directory = ListedKind::Known(EntryKind::Directory);
        let list = |drawer: &mut FileDrawer, name: &str, kind: ListedKind| {
            drawer.accept_listing(
                None,
                "/srv".into(),
                vec![Entry {
                    name: name.into(),
                    kind,
                    mtime: None,
                    size: None,
                }],
            );
            drawer.selected = Some(name.into());
            ListedEntry {
                parent: "/srv".into(),
                revision: drawer.listing_revision,
                name: name.into(),
                kind,
            }
        };
        let entry = list(&mut drawer, "report files", directory);
        let (op, status) = drawer
            .download_operation(
                &FileTarget::Listed(entry.clone()),
                destination.clone(),
                None,
            )
            .unwrap();
        assert!(matches!(op, Operation::GetDir {remote, local, ..}
            if remote == "/srv/report files" && local == destination.join("report files")));
        assert_eq!(
            status.outcome(&json!({"bytes_transferred":6,"files":2,"skipped":3})),
            r"Downloaded /srv/report files to C:\chosen\report files (2 files, 6 bytes, 3 links or special files skipped)."
        );
        assert!(
            status
                .outcome(&json!({"bytes_transferred":4,"cancelled":true}))
                .contains("4 bytes written to the temporary folder")
        );
        assert!(
            status
                .interrupted(3)
                .contains("at least 3 bytes written to the temporary folder")
        );

        let file = list(
            &mut drawer,
            "report files",
            ListedKind::Known(EntryKind::File),
        );
        assert!(
            drawer
                .download_operation(
                    &FileTarget::Listed(entry.clone()),
                    destination.clone(),
                    None
                )
                .is_err()
        );
        let (op, _) = drawer
            .download_operation(&FileTarget::Listed(file), destination.clone(), None)
            .unwrap();
        assert!(
            matches!(op, Operation::Get { overwrite: true, local, .. } if local == destination)
        );
        for name in [r"C:\redirect", "..", "NUL.log", "folder:stream"] {
            let entry = list(&mut drawer, name, directory);
            assert!(
                drawer
                    .download_operation(
                        &FileTarget::Listed(entry.clone()),
                        destination.clone(),
                        None
                    )
                    .is_err()
            );
        }
    }

    #[test]
    fn stale_picker_replies_cannot_start_a_download_or_consume_a_new_request() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            ..Default::default()
        };
        let closed = drawer.start_picker();
        drawer.close();
        drawer.open = true;
        assert!(drawer.awaiting_native_result());
        assert!(!drawer.finish_picker(closed));
        assert!(!drawer.busy());

        let active = drawer.start_picker();
        assert!(!drawer.finish_picker(closed));
        assert!(drawer.busy());
        assert!(drawer.finish_picker(active));
        assert!(!drawer.finish_picker(active));
        let disconnected = drawer.start_picker();
        drawer.observe_connection(2);
        assert!(!drawer.finish_picker(disconnected));
    }

    #[test]
    fn reconnect_discards_old_directory_picker_and_overwrite_consent() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            directory: Some("/old".into()),
            picking: Some(1),
            replace: true,
            queue: TransferQueue::files(
                vec![r"C:\queued".into()],
                "/old",
                true,
                false,
                false,
                TransferId {
                    pane: 1,
                    generation: 1,
                    serial: 1,
                },
            )
            .unwrap(),
            ..Default::default()
        };
        drawer.history.opened_log("/old/private.log");
        drawer
            .history
            .viewed_file("/old/private.txt", PreviewKind::Text(None));
        drawer.close();
        assert_eq!(drawer.history.recent_files().count(), 1);
        assert_eq!(drawer.history.recent_logs().count(), 1);
        drawer.open = true;
        drawer.observe_connection(2);
        assert!(drawer.open);
        assert_eq!(drawer.history.recent_files().count(), 0);
        assert_eq!(drawer.history.recent_logs().count(), 0);
        assert!(drawer.directory.is_none() && drawer.queue.remaining.is_empty());
        assert!(!drawer.replace && !drawer.busy());
        assert_eq!(drawer.generation, 2);
    }

    #[test]
    fn duplicate_listing_entries_fail_before_creating_native_item_keys() {
        let listing = json!({"entries":[{"filename":"twice"},{"filename":"twice"}]});
        assert!(directory_entries(&listing, SortOrder::Name).is_err());
    }
}
