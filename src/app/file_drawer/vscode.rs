use super::{text_draft::TextDraft, *};
use crate::app::text_diff::{Difference, MergePlan, plan_file_merge};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::{ErrorKind, Write},
    os::windows::fs::MetadataExt,
    process::Stdio,
    time::SystemTime,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) mod deployment;
pub(super) mod recent;

const RECOVERY_VERSION: u8 = 1;
const RECOVERY_RECORD: &str = "recovery.json";
const ORIGINAL_FILE: &str = "original.txt";
const ARCHIVE_MARKER: &str = "archived";
const WORK_DIRECTORY: &str = "work";
const COPY_SCAN_LIMIT: usize = 1024;
const COPY_DISPLAY_LIMIT: usize = 64;
const MAX_VERSION_NAME_CHARS: usize = 80;
const CODE_WORKSPACE_SUFFIX: &str = ".code-workspace";

pub struct Review {
    pub(super) draft: TextDraft,
    pub(super) changed: bool,
    pub(super) merged: bool,
    difference: Difference,
}

impl Review {
    #[cfg(test)]
    pub(super) fn merge(original: &str, current: &str, draft: &str) -> Result<Self> {
        Self::resolved(
            current,
            &plan_file_merge(original, current, draft)?.render(&[])?,
        )
    }

    pub(super) fn resolved(current: &str, text: &str) -> Result<Self> {
        Self::from_draft(TextDraft::new(text), current, true)
    }

    pub(super) fn snapshot(current: &str, text: &str) -> Result<Self> {
        Self::from_draft(TextDraft::new(text), current, false)
    }

    fn from_draft(draft: TextDraft, original: &str, merged: bool) -> Result<Self> {
        let text = draft.contents();
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES,
            "The reviewed text exceeds 256 KiB after preserving its original line endings"
        );
        Ok(Self {
            draft,
            changed: original != text,
            merged,
            difference: Difference::compare_files(original, &text),
        })
    }

    pub(super) fn view(&self) -> View {
        if !self.changed {
            return TextBlock::new()
                .text(if self.merged {
                    "The merge leaves the current remote file unchanged."
                } else {
                    "The working copy matches the captured remote file."
                })
                .into();
        }
        ScrollViewer::new()
            .max_height(300.0)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(difference_view(
                &self.difference,
                "Reviewed text differences",
                TextWrapping::NoWrap,
            ))
    }
}

pub(super) fn difference_view(difference: &Difference, name: &str, wrapping: TextWrapping) -> View {
    let mut text = difference
        .changes
        .iter()
        .map(|change| {
            format!(
                "{} line {} · {}",
                change.edit.verb(),
                change.line,
                change.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if difference.unaligned {
        text.push_str("\nThe changed sections are too large to align. Lines are shown by file.");
    }
    if difference.limited {
        text.push_str("\nAdditional changed lines are omitted.");
    }
    TextBlock::new()
        .automation_name(name)
        .is_text_selection_enabled(true)
        .text_wrapping(wrapping)
        .text(text)
        .into()
}

pub(super) enum MergeCandidate {
    Ready(Review),
    Conflicts(MergePlan),
}

impl MergeCandidate {
    pub(super) fn prepare(original: &str, current: &str, draft: &str) -> Result<Self> {
        let plan = plan_file_merge(original, current, draft)?;
        if plan.conflicts.is_empty() {
            Ok(Self::Ready(Review::resolved(current, &plan.render(&[])?)?))
        } else {
            Ok(Self::Conflicts(plan))
        }
    }
}

fn saved_copy_draft(mut base: TextDraft, saved: &str) -> TextDraft {
    // VS Code may normalize EOLs or drop the BOM on save. Apply changes using
    // the format of the remote file from which this copy was made.
    base.edit(saved.strip_prefix('\u{feff}').unwrap_or(saved));
    base
}

pub(super) fn pick_import_text(owner: usize) -> Result<Option<String>> {
    let Some(selection) = file_picker::pick(owner, file_picker::Purpose::ImportEditorCopy)? else {
        return Ok(None);
    };
    let text = w11term::sftp::local_preview_text(&selection.path, &TransferCancel::default())
        .context("Reading the local version to import")?;
    Ok(Some(text))
}

#[derive(Clone)]
pub enum Update {
    Opened(PathBuf),
    Listed(Arc<Catalog>),
    Reviewed {
        copy: PathBuf,
        review: Arc<Review>,
        can_reopen: bool,
    },
    SavedReview(PathBuf),
    DeploymentPrepared(Arc<deployment::Prepared>),
    Refreshed {
        current: String,
        review: Arc<Review>,
    },
    Conflicts {
        current: String,
        plan: Arc<MergePlan>,
    },
    Cancelled,
}

pub(super) struct Recovery {
    directory: PathBuf,
    names: WorkingNames,
    record: RecoveryRecord,
    original: String,
    index: Option<recent::Registration>,
}

#[derive(Clone, Default)]
pub struct Catalog {
    pub(super) copies: Vec<CopyEntry>,
    pub(super) limited: bool,
}

#[derive(Clone)]
pub(crate) struct CopyEntry {
    pub(super) path: PathBuf,
    pub(super) action: CopyAction,
    pub(super) label: String,
    pub(super) name: Option<String>,
    pub(super) modified: Option<SystemTime>,
    pub(super) archived: bool,
    pub(super) deployed_at: Option<SystemTime>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CopyAction {
    Local,
    Review,
    Merge,
    Manual,
}

impl CopyEntry {
    fn from_metadata(
        path: PathBuf,
        meta: &fs::Metadata,
        action: CopyAction,
        name: Option<String>,
        deployed_at: Option<SystemTime>,
    ) -> Self {
        let modified = meta.modified().ok();
        let time = deployed_at.or(modified).map_or_else(
            || "Modification time unavailable".into(),
            |time| {
                chrono::DateTime::<chrono::Local>::from(time)
                    .format("%Y-%m-%d %H:%M:%S %:z")
                    .to_string()
            },
        );
        let size = w11term::diagnostic_text::bytes(meta.len());
        let label = if matches!(action, CopyAction::Local | CopyAction::Review) {
            format!("{time} · {size}")
        } else {
            format!("{time} · {size} · Remote file changed")
        };
        let mut label = match &name {
            Some(name) => format!("{name} · {label}"),
            None => label,
        };
        if deployed_at.is_some() {
            label.push_str(" · Deployed");
        }
        Self {
            path,
            action,
            label,
            name,
            modified,
            archived: false,
            deployed_at,
        }
    }

    fn for_registered(
        draft: &Path,
        path: PathBuf,
        action: CopyAction,
        record: &RecoveryRecord,
        archived: bool,
    ) -> Result<Self> {
        let receipt = deployment::receipt(draft)?;
        let stored = deployment::stored_path(draft, &path, receipt.as_ref());
        let metadata = working_metadata(&stored)?;
        let mut entry = Self::from_metadata(
            path,
            &metadata,
            action,
            record.name.clone(),
            receipt.map(|value| value.acknowledged_at),
        );
        entry.archived = archived;
        Ok(entry)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CopyFormat {
    #[default]
    Editor,
    Exact,
}

#[derive(Clone, Serialize, Deserialize)]
struct RecoveryRecord {
    version: u8,
    target_sha256: String,
    original_sha256: String,
    filename: String,
    // Older recovery records used the original file's format for VS Code edits.
    #[serde(default)]
    format: CopyFormat,
    #[serde(default)]
    rollback: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

impl Recovery {
    pub(super) fn new(
        data: &Path,
        peer: &BookmarkPeer,
        remote_path: &str,
        name: &str,
        original: &str,
    ) -> Result<Self> {
        let target_sha256 = target_digest(peer, remote_path)?;
        let names = WorkingNames::new(name);
        Ok(Self {
            directory: data.join("editor-work").join(&target_sha256),
            original: original.into(),
            index: recent::Registration::new(data, peer, remote_path)?,
            record: RecoveryRecord {
                version: RECOVERY_VERSION,
                target_sha256,
                original_sha256: sha256(original.as_bytes()),
                filename: names.current.clone(),
                format: CopyFormat::Editor,
                rollback: false,
                name: None,
            },
            names,
        })
    }

    pub(super) fn open(self, text: &str, position: Option<SourcePosition>) -> Result<PathBuf> {
        let (folder, path) = self.create(text, CopyFormat::Editor)?;
        launch(&path, position)?;
        if let Some(index) = &self.index
            && let Err(error) = index.publish(&self.record.target_sha256, folder.path())
        {
            log::warn!("Could not index the VS Code working copy: {error:#}");
        }
        // VS Code may continue editing the file after w11term closes or uploads.
        let _ = folder.keep();
        Ok(path)
    }

    fn create(&self, text: &str, format: CopyFormat) -> Result<(tempfile::TempDir, PathBuf)> {
        let record = RecoveryRecord {
            format,
            ..self.record.clone()
        };
        create_working_copy(&self.directory, &record, Some(&self.original), text)
    }

    pub(super) fn pick(self, owner: usize) -> Result<Update> {
        ensure!(
            regular_directory(&self.directory),
            "No recoverable VS Code copies for this SSH file"
        );
        let Some(copy) = file_picker::pick(
            owner,
            file_picker::Purpose::RecoverEditorCopy(self.directory.clone()),
        )?
        else {
            return Ok(Update::Cancelled);
        };
        self.review(copy.path, None)
    }

    pub(super) fn import(&self, text: &str) -> Result<Update> {
        let review = Arc::new(Review::snapshot(&self.original, text)?);
        let copy = self.save_local_copy(text)?;
        Ok(Update::Reviewed {
            copy,
            review,
            can_reopen: true,
        })
    }

    pub(super) fn save_local_copy(&self, text: &str) -> Result<PathBuf> {
        let index = self
            .index
            .as_ref()
            .context("The working-copy index is unavailable")?;
        let (folder, copy) = self.create(text, CopyFormat::Exact)?;
        index.publish(&self.record.target_sha256, folder.path())?;
        let _ = folder.keep();
        Ok(copy)
    }

    pub(super) fn prepare_deployment(&self, text: &str) -> Result<deployment::Prepared> {
        let index = self
            .index
            .as_ref()
            .context("The working-copy index is unavailable")?;
        let (folder, _) = self.create(text, CopyFormat::Exact)?;
        let prepared = deployment::Prepared::stage(folder.path(), text)?;
        index.publish(&self.record.target_sha256, folder.path())?;
        let _ = folder.keep();
        Ok(prepared)
    }

    pub(super) fn review(self, copy: PathBuf, editor_draft: Option<TextDraft>) -> Result<Update> {
        Ok(match self.read(&copy, editor_draft)? {
            MergeCandidate::Ready(review) => Update::Reviewed {
                can_reopen: !is_workspace_copy(&copy)
                    && deployment::confirmed_draft(&copy)?.is_none(),
                copy,
                review: Arc::new(review),
            },
            MergeCandidate::Conflicts(plan) => Update::Conflicts {
                current: self.original,
                plan: Arc::new(plan),
            },
        })
    }

    pub(super) fn catalog(&self) -> Result<Catalog> {
        catalog(
            &self.directory,
            &self.record.target_sha256,
            &self.names,
            Some(&self.record.original_sha256),
            false,
        )
    }

    fn read(&self, path: &Path, editor_draft: Option<TextDraft>) -> Result<MergeCandidate> {
        let draft = path
            .parent()
            .filter(|work| work.ends_with(WORK_DIRECTORY))
            .and_then(Path::parent)
            .context("Choose a VS Code working copy created for this SSH file")?;
        let registered = draft
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .zip(fs::canonicalize(&self.directory).ok())
            .is_some_and(|(parent, directory)| parent == directory);
        ensure!(
            registered,
            "Choose a VS Code working copy created for this SSH file"
        );
        let record = self.registered_record(draft)?;
        ensure!(
            path.file_name() == Some(std::ffi::OsStr::new(&record.filename)),
            "Choose a VS Code working copy created for this SSH file"
        );
        ensure!(
            !archived_copy(draft)?,
            "Return this version to active copies from Archived versions before recovering it"
        );
        let (saved, format) = read_version(draft, path, &record)?;
        if record.original_sha256 == self.record.original_sha256 {
            let review = if format == CopyFormat::Exact {
                Review::snapshot(&self.original, &saved)
            } else {
                let base = editor_draft.unwrap_or_else(|| TextDraft::new(&self.original));
                Review::from_draft(saved_copy_draft(base, &saved), &self.original, false)
            };
            return review.map(MergeCandidate::Ready);
        }
        let base = read_original(draft, &record)?;
        let saved = if format == CopyFormat::Exact {
            saved
        } else {
            saved_copy_draft(TextDraft::new(&base), &saved).contents()
        };
        MergeCandidate::prepare(&base, &self.original, &saved)
            .context("Open the local copy in VS Code if the edits need a manual merge")
    }

    fn registered_record(&self, draft: &Path) -> Result<RecoveryRecord> {
        registered_record(draft, &self.record.target_sha256, &self.names)
    }
}

fn read_version(
    draft: &Path,
    work: &Path,
    record: &RecoveryRecord,
) -> Result<(String, CopyFormat)> {
    let (text, deployed) = deployment::saved_content(draft, work)?;
    let format = if deployed || record.rollback {
        CopyFormat::Exact
    } else {
        record.format
    };
    Ok((text, format))
}

fn create_working_copy(
    directory: &Path,
    record: &RecoveryRecord,
    original: Option<&str>,
    text: &str,
) -> Result<(tempfile::TempDir, PathBuf)> {
    ensure!(
        text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
        "Working copies support UTF-8 text up to 256 KiB without NUL bytes"
    );
    fs::create_dir_all(directory).context("Creating the local editor working directory")?;
    ensure!(
        regular_directory(directory),
        "The local editor working directory must be a regular directory"
    );
    let prefix = format!(
        "draft-{}-",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    );
    let folder = tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(directory)?;
    let work = folder.path().join(WORK_DIRECTORY);
    fs::create_dir(&work)?;
    let path = work.join(&record.filename);
    write_new(&path, text.as_bytes()).context("Saving the local working copy")?;
    if let Some(original) = original {
        write_new(&folder.path().join(ORIGINAL_FILE), original.as_bytes())
            .context("Saving the original remote text for working-copy recovery")?;
    }
    write_new(
        &folder.path().join(RECOVERY_RECORD),
        &serde_json::to_vec(record)?,
    )
    .context("Saving the working-copy recovery record")?;
    Ok((folder, path))
}

fn read_original(draft: &Path, record: &RecoveryRecord) -> Result<String> {
    let original =
        w11term::sftp::local_preview_text(&draft.join(ORIGINAL_FILE), &TransferCancel::default())
            .context("The original remote text is unavailable for this copy")?;
    ensure!(
        sha256(original.as_bytes()) == record.original_sha256,
        "The saved original does not match its recovery record"
    );
    Ok(original)
}

fn catalog(
    directory: &Path,
    target: &str,
    names: &WorkingNames,
    current_hash: Option<&str>,
    archived: bool,
) -> Result<Catalog> {
    let meta = match fs::symlink_metadata(directory) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Catalog::default()),
        Err(error) => return Err(error).context("Reading the local working-copy directory"),
    };
    ensure!(
        meta.is_dir() && !reparse_point(&meta),
        "The local editor working directory must be a regular directory"
    );
    let mut catalog = Catalog::default();
    for (index, entry) in fs::read_dir(directory)?.enumerate() {
        if index == COPY_SCAN_LIMIT {
            catalog.limited = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let draft = entry.path();
        let Ok(record) = registered_record(&draft, target, names) else {
            continue;
        };
        if archived_copy(&draft).ok() != Some(archived) {
            continue;
        }
        let path = draft.join(WORK_DIRECTORY).join(&record.filename);
        let action = match current_hash {
            None => CopyAction::Local,
            Some(hash) if hash == record.original_sha256 => CopyAction::Review,
            Some(_)
                if fs::symlink_metadata(draft.join(ORIGINAL_FILE))
                    .is_ok_and(|meta| meta.is_file() && !reparse_point(&meta)) =>
            {
                CopyAction::Merge
            }
            Some(_) => CopyAction::Manual,
        };
        if let Ok(entry) = CopyEntry::for_registered(&draft, path, action, &record, archived) {
            catalog.copies.push(entry);
        }
    }
    catalog.copies.sort_unstable_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    catalog.limited |= catalog.copies.len() > COPY_DISPLAY_LIMIT;
    catalog.copies.truncate(COPY_DISPLAY_LIMIT);
    Ok(catalog)
}

fn archived_copy(draft: &Path) -> Result<bool> {
    match fs::symlink_metadata(draft.join(ARCHIVE_MARKER)) {
        Ok(meta) => {
            ensure!(
                meta.is_file() && !reparse_point(&meta),
                "Invalid working-copy archive marker"
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("Checking the working-copy archive marker"),
    }
}

fn registered_record(draft: &Path, target: &str, names: &WorkingNames) -> Result<RecoveryRecord> {
    ensure!(
        regular_directory(draft) && regular_directory(&draft.join(WORK_DIRECTORY)),
        "Choose a VS Code working copy created for this SSH file"
    );
    let record =
        w11term::sftp::local_preview_text(&draft.join(RECOVERY_RECORD), &TransferCancel::default())
            .context("Reading the VS Code recovery record")?;
    let mut record: RecoveryRecord =
        serde_json::from_str(&record).context("Reading the VS Code recovery record")?;
    ensure!(
        record.version == RECOVERY_VERSION
            && record.target_sha256 == target
            && names.contains(&record.filename),
        "Choose a VS Code working copy created for this SSH file"
    );
    record.name = record
        .name
        .as_deref()
        .and_then(|name| valid_version_name(name).ok().flatten())
        .map(str::to_owned);
    Ok(record)
}

fn valid_version_name(name: &str) -> Result<Option<&str>> {
    let name = name.trim();
    ensure!(
        name.chars().take(MAX_VERSION_NAME_CHARS + 1).count() <= MAX_VERSION_NAME_CHARS
            && !name.chars().any(char::is_control),
        "Use a single line of up to {MAX_VERSION_NAME_CHARS} characters for the version name"
    );
    Ok((!name.is_empty()).then_some(name))
}

fn target_digest(peer: &BookmarkPeer, remote_path: &str) -> Result<String> {
    Ok(sha256(&serde_json::to_vec(&(peer, remote_path))?))
}

fn regular_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !reparse_point(&meta))
}

fn working_metadata(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path).context("Reading the saved working copy")?;
    ensure!(
        meta.is_file() && !reparse_point(&meta),
        "Choose a regular saved working copy"
    );
    Ok(meta)
}

fn reparse_point(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn sha256(bytes: &[u8]) -> String {
    format!(
        "{:x}",
        bytes::Bytes::copy_from_slice(&Sha256::digest(bytes))
    )
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

struct WorkingNames {
    current: String,
    legacy: Option<String>,
}

impl WorkingNames {
    fn new(name: &str) -> Self {
        let old_name = local_filename(name);
        if let Some(stem) = workspace_stem(&old_name) {
            let stem = if stem.is_empty() { "remote-file" } else { stem };
            Self {
                current: format!("{stem}.txt"),
                legacy: Some(old_name),
            }
        } else {
            Self {
                current: old_name,
                legacy: None,
            }
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.current == name || self.legacy.as_deref() == Some(name)
    }
}

fn workspace_stem(name: &str) -> Option<&str> {
    let (stem, suffix) =
        name.split_at_checked(name.len().checked_sub(CODE_WORKSPACE_SUFFIX.len())?)?;
    suffix
        .eq_ignore_ascii_case(CODE_WORKSPACE_SUFFIX)
        .then_some(stem)
}

fn is_workspace_copy(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(workspace_stem)
        .is_some()
}

fn local_filename(name: &str) -> String {
    if validate_download_name(name).is_ok() {
        return name.into();
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= 16
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    extension.map_or_else(
        || "remote-file.txt".into(),
        |extension| format!("remote-file.{extension}"),
    )
}

pub(super) fn reopen(path: PathBuf) -> Result<PathBuf> {
    ensure!(
        deployment::confirmed_draft(&path)?.is_none(),
        "Use Edit copy to create a new version from the deployed snapshot"
    );
    w11term::sftp::local_preview_text(&path, &TransferCancel::default())?;
    launch(&path, None)?;
    Ok(path)
}

fn launch_arguments(path: &Path, position: Option<SourcePosition>) -> Vec<OsString> {
    let mut args = vec![OsString::from("--reuse-window")];
    let mut file = path.as_os_str().to_owned();
    if let Some(position) = position {
        args.push(OsString::from("--goto"));
        file.push(format!(":{position}"));
    }
    args.push(file);
    args
}

fn launch(path: &Path, position: Option<SourcePosition>) -> Result<()> {
    ensure!(
        !is_workspace_copy(path),
        "Use Edit copy to save this older working copy as text before opening it in VS Code"
    );
    let args = launch_arguments(path, position);
    #[cfg(feature = "ui-smoke")]
    if let Some(trace) = std::env::var_os("W11TERM_TEST_CODE_TRACE") {
        let target = args
            .last()
            .and_then(|file| file.to_str())
            .context("Invalid working-copy path")?;
        std::fs::write(trace, target)?;
        return Ok(());
    }

    ensure!(
        !w11term::control::is_elevated()?,
        "Open in VS Code is unavailable while w11term is running as administrator"
    );
    let code = code_executable().context("Could not find an installed VS Code Code.exe")?;
    std::process::Command::new(code)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Opening the working copy in VS Code")?;
    Ok(())
}

fn code_executable() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(|path| PathBuf::from(path).join("Programs/Microsoft VS Code/Code.exe"));
    let machines = ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|path| PathBuf::from(path).join("Microsoft VS Code/Code.exe"));
    let path = std::env::var_os("PATH");
    let portable = path
        .as_ref()
        .into_iter()
        .flat_map(std::env::split_paths)
        .flat_map(|dir| {
            [
                Some(dir.join("Code.exe")),
                dir.parent()
                    .filter(|_| dir.ends_with("bin") && dir.join("code.cmd").is_file())
                    .map(|parent| parent.join("Code.exe")),
            ]
            .into_iter()
            .flatten()
        });
    local
        .into_iter()
        .chain(machines)
        .chain(portable)
        .find(|path| path.is_absolute() && path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(host: &str, user: &str, port: u16, fingerprint: &str) -> Result<BookmarkPeer> {
        Ok(serde_json::from_value(serde_json::json!({
            "host": host, "user": user, "port": port, "fingerprint": fingerprint
        }))?)
    }

    #[test]
    fn reads_a_saved_copy_and_preserves_the_remote_bom_and_mixed_endings() -> Result<()> {
        let original = "\u{feff}keep\r\nold\nlast\r\n";
        let data = tempfile::tempdir()?;
        let peer = peer("server", "alice", 22, "SHA256:key")?;
        let recovery = Recovery::new(data.path(), &peer, "/readme.txt", "readme.txt", original)?;
        let (folder, path) = recovery.create("keep\nnew\nlast\n", CopyFormat::Editor)?;
        let record_path = folder.path().join(RECOVERY_RECORD);
        let mut legacy: Value = serde_json::from_slice(&fs::read(&record_path)?)?;
        legacy.as_object_mut().unwrap().remove("format");
        fs::write(record_path, serde_json::to_vec(&legacy)?)?;
        let MergeCandidate::Ready(review) = recovery.read(&path, Some(TextDraft::new(original)))?
        else {
            panic!("expected a review of the legacy working copy");
        };
        assert!(review.changed);
        assert_eq!(review.draft.contents(), "\u{feff}keep\r\nnew\nlast\r\n");
        assert_eq!(WorkingNames::new("bad:name.rs").current, "remote-file.rs");
        assert_eq!(
            WorkingNames::new("quoted name [雪].md").current,
            "quoted name [雪].md"
        );
        std::fs::write(&path, b"not\0text")?;
        assert!(recovery.read(&path, None).is_err());
        Ok(())
    }

    #[test]
    fn source_line_is_part_of_one_native_local_file_argument() {
        let path = Path::new(r"C:\user files\work\雪 & debug.py");
        assert_eq!(
            launch_arguments(path, NonZeroUsize::new(42).map(Into::into)),
            [
                "--reuse-window",
                "--goto",
                r"C:\user files\work\雪 & debug.py:42"
            ]
        );
        let position = SourcePosition {
            line: NonZeroUsize::new(42).unwrap(),
            column: NonZeroUsize::new(7),
        };
        assert_eq!(
            launch_arguments(path, Some(position)),
            [
                "--reuse-window",
                "--goto",
                r"C:\user files\work\雪 & debug.py:42:7"
            ]
        );
        assert_eq!(
            launch_arguments(path, None),
            ["--reuse-window", r"C:\user files\work\雪 & debug.py"]
        );
    }

    #[test]
    fn remote_workspace_documents_use_text_working_names() {
        for (remote, working) in [
            ("project.code-workspace", "project.txt"),
            ("雪.CoDe-WoRkSpAcE", "雪.txt"),
            (".code-workspace", "remote-file.txt"),
        ] {
            let names = WorkingNames::new(remote);
            assert_eq!(names.current, working);
            assert!(names.contains(remote));
            assert!(is_workspace_copy(Path::new(remote)));
            assert!(!is_workspace_copy(Path::new(working)));
        }
        let already_text = WorkingNames::new("project.code-workspace.txt");
        assert_eq!(already_text.current, "project.code-workspace.txt");
        assert!(!already_text.contains("project.code-workspace"));
    }

    #[test]
    fn older_workspace_copies_still_recover_as_text() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer("server", "alice", 22, "SHA256:key")?;
        let remote = "/project/settings.code-workspace";
        let name = "settings.code-workspace";
        let original = "{\"label\":\"original\"}\n";
        let edited = "{\"label\":\"recovered\"}\n";
        let recovery = Recovery::new(data.path(), &peer, remote, name, original)?;
        let legacy_record = RecoveryRecord {
            version: RECOVERY_VERSION,
            target_sha256: recovery.record.target_sha256.clone(),
            original_sha256: recovery.record.original_sha256.clone(),
            filename: name.into(),
            format: CopyFormat::Editor,
            rollback: false,
            name: None,
        };
        let (legacy, old_copy) =
            create_working_copy(&recovery.directory, &legacy_record, Some(original), edited)?;
        recovery
            .index
            .as_ref()
            .unwrap()
            .publish(&legacy_record.target_sha256, legacy.path())?;
        let new_copy = recovery.save_local_copy(edited)?;
        assert_eq!(new_copy.file_name().unwrap(), "settings.txt");
        assert_eq!(fs::read_to_string(&new_copy)?, edited);
        assert_eq!(recovery.catalog()?.copies.len(), 2);

        let files = recent::list(data.path(), &peer)?;
        assert_eq!(files.paths[0].path, remote);
        let target = &files.paths[0].target;
        assert_eq!(target.review(&old_copy)?.text, edited);
        assert_eq!(target.review(&new_copy)?.text, edited);
        let wrong_copy = old_copy.with_file_name("settings.txt");
        fs::write(&wrong_copy, edited)?;
        assert!(target.review(&wrong_copy).is_err());

        let error = target.reopen(old_copy.clone()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("save this older working copy as text")
        );
        let Update::Reviewed {
            can_reopen, review, ..
        } = recovery.review(old_copy.clone(), None)?
        else {
            panic!("expected a review of the original-version working copy");
        };
        assert!(!can_reopen);
        assert_eq!(review.draft.contents(), edited);
        assert_eq!(fs::read_to_string(&old_copy)?, edited);

        let source = target.edit_source(&old_copy)?;
        assert!(source.requires_text_copy);
        let (entry, _, _) = target.save_edit(&source, source.text.clone())?;
        assert_eq!(entry.path.file_name().unwrap(), "settings.txt");
        assert_eq!(fs::read_to_string(&entry.path)?, edited);
        Ok(())
    }

    #[test]
    fn importing_from_the_connected_editor_registers_an_exact_draft_for_that_ssh_file() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        let peer = peer("server", "alice", 22, "SHA256:key")?;
        let remote = "/project/deploy.sh";
        let original = "first 雪\nseparator\nlast\n";
        let imported = "\u{feff}first 雪\r\nseparator\nlast\n";
        let recovery_for =
            |current| Recovery::new(data.path(), &peer, remote, "deploy.sh", current);
        let recovery = recovery_for(original)?;
        assert!(recovery.import("contains\0binary").is_err());
        assert!(recovery.catalog()?.copies.is_empty());

        let Update::Reviewed { copy, review, .. } = recovery.import(imported)? else {
            panic!("expected a review of the imported draft");
        };
        assert!(review.changed);
        assert_eq!(review.draft.contents(), imported);
        assert_eq!(fs::read(&copy)?, imported.as_bytes());
        assert_eq!(copy.file_name().unwrap(), "deploy.sh");
        let files = recent::list(data.path(), &peer)?;
        assert_eq!(files.paths.len(), 1);
        assert_eq!(files.paths[0].path, remote);
        assert_eq!(files.paths[0].copies[0].path, copy);
        let reopened = files.paths[0].target.review(&copy)?;
        assert_eq!(reopened.text, imported);
        assert!(!reopened.difference.unwrap().changes.is_empty());
        for editor_draft in [Some(TextDraft::new(original)), None] {
            let Update::Reviewed { review, .. } =
                recovery_for(original)?.review(copy.clone(), editor_draft)?
            else {
                panic!("expected another review of the formatting-only import");
            };
            assert!(review.changed);
            assert_eq!(review.draft.contents(), imported);
        }
        let current = "first 雪\nseparator\nnew remote tail\n";
        let Update::Reviewed { review, .. } = recovery_for(current)?.review(copy, None)? else {
            panic!("expected a clean merge with a separate remote edit");
        };
        assert!(review.changed);
        assert!(review.merged);
        assert_eq!(
            review.draft.contents(),
            "\u{feff}first 雪\r\nseparator\nnew remote tail\n"
        );
        Ok(())
    }

    #[test]
    fn restores_a_registered_copy_against_the_original_remote_bytes() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer("server", "alice", 22, "SHA256:key")?;
        let original = "\u{feff}keep\r\nold\nlast\r\n";
        let target = |base: &str| {
            Recovery::new(
                data.path(),
                &peer,
                "/project/recovery.json",
                "recovery.json",
                base,
            )
        };
        let (folder, path) =
            target(original)?.create("keep\r\nunsaved in editor\nlast\r\n", CopyFormat::Editor)?;
        assert_eq!(path.file_name().unwrap(), "recovery.json");
        assert_eq!(
            fs::read_to_string(&path)?,
            "keep\r\nunsaved in editor\nlast\r\n"
        );
        fs::write(&path, "keep\nnew\nlast\n")?;
        let MergeCandidate::Ready(review) = target(original)?.read(&path, None)? else {
            panic!("expected a direct review");
        };
        assert_eq!(review.draft.contents(), "\u{feff}keep\r\nnew\nlast\r\n");
        assert!(review.changed);
        assert!(!review.merged);
        let competing = original.replace("\r\n", "\n");
        let MergeCandidate::Ready(merged) = target(&competing)?.read(&path, None)? else {
            panic!("expected a clean merge");
        };
        assert!(merged.merged);
        assert_eq!(merged.draft.contents(), "\u{feff}keep\nnew\nlast\n");
        assert_eq!(fs::read_to_string(&path)?, "keep\nnew\nlast\n");
        let base = folder.path().join(ORIGINAL_FILE);
        fs::write(&base, "tampered")?;
        let error = target(&competing)?.read(&path, None).err().unwrap();
        assert!(error.to_string().contains("does not match"));
        fs::remove_file(base)?;
        let error = target(&competing)?.read(&path, None).err().unwrap();
        assert!(
            error
                .to_string()
                .contains("original remote text is unavailable")
        );
        assert!(target(original)?.read(&path, None).is_ok());
        fs::remove_file(folder.path().join(RECOVERY_RECORD))?;
        assert!(target(original)?.read(&path, None).is_err());
        Ok(())
    }

    #[test]
    fn scopes_recovery_to_the_registered_endpoint_path_and_filename() -> Result<()> {
        let data = tempfile::tempdir()?;
        let original_peer = peer("server", "alice", 22, "SHA256:key")?;
        let original = "old";
        let root = |peer: &BookmarkPeer, path: &str| {
            Recovery::new(data.path(), peer, path, "file.txt", original)
        };
        let target = root(&original_peer, "/project/file.txt")?;
        let (_folder, path) = target.create("draft", CopyFormat::Editor)?;
        for other in [
            peer("other", "alice", 22, "SHA256:key")?,
            peer("server", "bob", 22, "SHA256:key")?,
            peer("server", "alice", 2222, "SHA256:key")?,
            peer("server", "alice", 22, "SHA256:changed")?,
        ] {
            let other_target = root(&other, "/project/file.txt")?;
            fs::create_dir_all(&other_target.directory)?;
            assert!(other_target.read(&path, None).is_err());
        }
        let other_path = root(&original_peer, "/other/file.txt")?;
        fs::create_dir_all(&other_path.directory)?;
        assert!(other_path.read(&path, None).is_err());
        let wrong_filename = path.with_file_name("other.txt");
        fs::copy(&path, &wrong_filename)?;
        assert!(target.read(&wrong_filename, None).is_err());
        Ok(())
    }

    #[test]
    fn lists_registered_copies_by_modification_time_and_marks_changed_baselines() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer("server", "alice", 22, "SHA256:key")?;
        let target = |original: &str| {
            Recovery::new(
                data.path(),
                &peer,
                "/project/file.txt",
                "file.txt",
                original,
            )
        };
        let current = target("current")?;
        assert!(current.catalog()?.copies.is_empty());
        let (_older, older) = current.create("older edit", CopyFormat::Editor)?;
        let (newer_folder, newer) =
            target("earlier baseline")?.create("newer edit", CopyFormat::Editor)?;
        let earlier = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for (path, time) in [
            (&older, earlier),
            (&newer, earlier + Duration::from_secs(60)),
        ] {
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_modified(time)?;
        }
        let (unregistered, _) = current.create("unregistered edit", CopyFormat::Editor)?;
        fs::remove_file(unregistered.path().join(RECOVERY_RECORD))?;
        let (_missing, missing) = current.create("deleted copy", CopyFormat::Editor)?;
        fs::remove_file(missing)?;

        let catalog = current.catalog()?;
        assert!(!catalog.limited);
        assert_eq!(catalog.copies.len(), 2);
        assert_eq!(catalog.copies[0].path, newer);
        assert_eq!(catalog.copies[1].path, older);
        assert_eq!(catalog.copies[0].action, CopyAction::Merge);
        assert!(catalog.copies[0].label.ends_with("Remote file changed"));
        assert_eq!(catalog.copies[1].action, CopyAction::Review);
        assert!(catalog.copies[1].label.ends_with("10 B"));
        fs::remove_file(newer_folder.path().join(ORIGINAL_FILE))?;
        assert_eq!(current.catalog()?.copies[0].action, CopyAction::Manual);
        Ok(())
    }
}
