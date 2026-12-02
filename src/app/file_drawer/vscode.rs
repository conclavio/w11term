use super::{text_draft::TextDraft, *};
use crate::app::text_diff::Difference;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, os::windows::fs::MetadataExt, process::Stdio};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const RECOVERY_VERSION: u8 = 1;
const RECOVERY_RECORD: &str = "recovery.json";
const WORK_DIRECTORY: &str = "work";

pub struct Review {
    pub(super) draft: TextDraft,
    pub(super) changed: bool,
    difference: Difference,
}

impl Review {
    pub(super) fn read(path: &Path, mut base: TextDraft, original: &str) -> Result<Self> {
        let saved = w11term::sftp::local_preview_text(path, &TransferCancel::default())?;
        // VS Code may normalize the displayed EOLs or drop the BOM when it
        // saves. Apply text changes through the editor's existing format rules.
        base.edit(saved.strip_prefix('\u{feff}').unwrap_or(&saved));
        let text = base.contents();
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES,
            "The reviewed text exceeds 256 KiB after preserving its original line endings"
        );
        Ok(Self {
            draft: base,
            changed: original != text,
            difference: Difference::compare_files(original, &text),
        })
    }

    pub(super) fn view(&self) -> View {
        if !self.changed {
            return TextBlock::new()
                .text("The working copy matches the captured remote file.")
                .into();
        }
        let mut text = self
            .difference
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
        if self.difference.unaligned {
            text.push_str(
                "\nThe changed sections are too large to align. Lines are shown by file.",
            );
        }
        if self.difference.limited {
            text.push_str(
                "\nAdditional changed lines are omitted. Use the editor to inspect the full draft.",
            );
        }
        ScrollViewer::new()
            .max_height(300.0)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(
                TextBlock::new()
                    .automation_name("VS Code text differences")
                    .is_text_selection_enabled(true)
                    .text(text),
            )
    }
}

#[derive(Clone)]
pub enum Update {
    Opened(PathBuf),
    Reviewed { copy: PathBuf, review: Arc<Review> },
    Cancelled,
}

pub(super) struct Recovery {
    directory: PathBuf,
    record: RecoveryRecord,
}

#[derive(Serialize, Deserialize)]
struct RecoveryRecord {
    version: u8,
    target_sha256: String,
    original_sha256: String,
    filename: String,
}

impl Recovery {
    pub(super) fn new(
        data: &Path,
        peer: &BookmarkPeer,
        remote_path: &str,
        name: &str,
        original: &str,
    ) -> Result<Self> {
        let target = serde_json::to_vec(&(peer, remote_path))?;
        let target_sha256 = sha256(&target);
        Ok(Self {
            directory: data.join("editor-work").join(&target_sha256),
            record: RecoveryRecord {
                version: RECOVERY_VERSION,
                target_sha256,
                original_sha256: sha256(original.as_bytes()),
                filename: working_name(name),
            },
        })
    }

    pub(super) fn open(self, text: &str) -> Result<PathBuf> {
        let (folder, path) = self.create(text)?;
        launch(&path)?;
        // VS Code may continue editing the file after w11term closes or uploads.
        let _ = folder.keep();
        Ok(path)
    }

    fn create(&self, text: &str) -> Result<(tempfile::TempDir, PathBuf)> {
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
            "Open in VS Code supports UTF-8 text up to 256 KiB without NUL bytes"
        );
        fs::create_dir_all(&self.directory)
            .context("Creating the local editor working directory")?;
        ensure!(
            regular_directory(&self.directory),
            "The local editor working directory must be a regular directory"
        );
        let prefix = format!(
            "draft-{}-",
            chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
        );
        let folder = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(&self.directory)?;
        let work = folder.path().join(WORK_DIRECTORY);
        fs::create_dir(&work)?;
        let path = work.join(&self.record.filename);
        write_new(&path, text.as_bytes()).context("Saving the initial VS Code copy")?;
        write_new(
            &folder.path().join(RECOVERY_RECORD),
            &serde_json::to_vec(&self.record)?,
        )
        .context("Saving the VS Code recovery record")?;
        Ok((folder, path))
    }

    pub(super) fn pick(self, owner: usize, original: &str) -> Result<Update> {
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
        let review = self.read(&copy.path, original)?;
        Ok(Update::Reviewed {
            copy: copy.path,
            review: Arc::new(review),
        })
    }

    fn read(&self, path: &Path, original: &str) -> Result<Review> {
        let (work, draft) = path
            .parent()
            .filter(|work| work.ends_with(WORK_DIRECTORY))
            .and_then(|work| work.parent().map(|draft| (work, draft)))
            .context("Choose a VS Code working copy created for this SSH file")?;
        let registered = draft
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .zip(fs::canonicalize(&self.directory).ok())
            .is_some_and(|(parent, directory)| parent == directory);
        ensure!(
            registered && regular_directory(draft) && regular_directory(work),
            "Choose a VS Code working copy created for this SSH file"
        );
        let record = w11term::sftp::local_preview_text(
            &draft.join(RECOVERY_RECORD),
            &TransferCancel::default(),
        )
        .context("Reading the VS Code recovery record")?;
        let record: RecoveryRecord =
            serde_json::from_str(&record).context("Reading the VS Code recovery record")?;
        ensure!(
            record.version == RECOVERY_VERSION
                && record.target_sha256 == self.record.target_sha256
                && record.filename == self.record.filename
                && path
                    .file_name()
                    .is_some_and(|name| name == record.filename.as_str()),
            "Choose a VS Code working copy created for this SSH file"
        );
        ensure!(
            record.original_sha256 == self.record.original_sha256,
            "The remote file changed since this copy was created. Open the local copy in VS Code to merge your edits manually."
        );
        Review::read(path, TextDraft::new(original), original)
    }
}

fn regular_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    })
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

fn working_name(name: &str) -> String {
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
    w11term::sftp::local_preview_text(&path, &TransferCancel::default())?;
    launch(&path)?;
    Ok(path)
}

fn launch(path: &Path) -> Result<()> {
    #[cfg(feature = "ui-smoke")]
    if let Some(trace) = std::env::var_os("W11TERM_TEST_CODE_TRACE") {
        std::fs::write(trace, path.to_str().context("Invalid working-copy path")?)?;
        return Ok(());
    }

    ensure!(
        !w11term::control::is_elevated()?,
        "Open in VS Code is unavailable while w11term is running as administrator"
    );
    let code = code_executable().context("Could not find an installed VS Code Code.exe")?;
    std::process::Command::new(code)
        .arg("--reuse-window")
        .arg(path)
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
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("readme.txt");
        std::fs::write(&path, "keep\nnew\nlast\n")?;
        let review = Review::read(&path, TextDraft::new(original), original)?;
        assert!(review.changed);
        assert_eq!(review.draft.contents(), "\u{feff}keep\r\nnew\nlast\r\n");
        assert_eq!(working_name("bad:name.rs"), "remote-file.rs");
        assert_eq!(working_name("quoted name [雪].md"), "quoted name [雪].md");
        std::fs::write(&path, b"not\0text")?;
        assert!(Review::read(&path, TextDraft::new(original), original).is_err());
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
        let (folder, path) = target(original)?.create("keep\r\nunsaved in editor\nlast\r\n")?;
        assert_eq!(path.file_name().unwrap(), "recovery.json");
        assert_eq!(
            fs::read_to_string(&path)?,
            "keep\r\nunsaved in editor\nlast\r\n"
        );
        fs::write(&path, "keep\nnew\nlast\n")?;
        let review = target(original)?.read(&path, original)?;
        assert_eq!(review.draft.contents(), "\u{feff}keep\r\nnew\nlast\r\n");
        assert!(review.changed);
        let competing = original.replace("\r\n", "\n");
        let error = target(&competing)?.read(&path, &competing).err().unwrap();
        assert!(error.to_string().contains("remote file changed"));
        assert_eq!(fs::read_to_string(&path)?, "keep\nnew\nlast\n");
        fs::remove_file(folder.path().join(RECOVERY_RECORD))?;
        assert!(target(original)?.read(&path, original).is_err());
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
        let (_folder, path) = target.create("draft")?;
        for other in [
            peer("other", "alice", 22, "SHA256:key")?,
            peer("server", "bob", 22, "SHA256:key")?,
            peer("server", "alice", 2222, "SHA256:key")?,
            peer("server", "alice", 22, "SHA256:changed")?,
        ] {
            let other_target = root(&other, "/project/file.txt")?;
            fs::create_dir_all(&other_target.directory)?;
            assert!(other_target.read(&path, original).is_err());
        }
        let other_path = root(&original_peer, "/other/file.txt")?;
        fs::create_dir_all(&other_path.directory)?;
        assert!(other_path.read(&path, original).is_err());
        let wrong_filename = path.with_file_name("other.txt");
        fs::copy(&path, &wrong_filename)?;
        assert!(target.read(&wrong_filename, original).is_err());
        Ok(())
    }
}
