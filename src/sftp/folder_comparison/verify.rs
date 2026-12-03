use super::*;
use std::fs::File;
use upload_directory::{Source, open_child, source_root};

pub const FILE_VERIFICATION_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VerifiedFolderFile {
    pub reference_sha256: String,
    pub current_sha256: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ComparedFolderText {
    pub reference: String,
    pub current: String,
}

#[derive(Clone, Copy, Debug)]
pub enum ComparedRemoteContent {
    Text,
    Sha256,
}

impl VerifiedFolderFile {
    pub fn contents_match(&self) -> bool {
        self.reference_sha256 == self.current_sha256
    }
}

pub fn valid_comparison_file_path(path: &str) -> bool {
    path.len() <= find::MAX_PATH_BYTES
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.contains('\\')
                && !part.chars().any(char::is_control)
        })
}

pub fn valid_folder_comparison_root(root: &str) -> bool {
    root.len() <= find::MAX_PATH_BYTES
        && root
            .strip_prefix('/')
            .is_some_and(|path| path.is_empty() || valid_comparison_file_path(path))
}

fn open_windows_reference(
    root: &Path,
    relative: &str,
    cancel: &TransferCancel,
) -> Result<(File, u64)> {
    ensure!(!cancel.is_cancelled(), "File comparison cancelled");
    let (parent, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let mut directory = source_root(root)?;
    for part in parent.split('/').filter(|part| !part.is_empty()) {
        ensure!(!cancel.is_cancelled(), "File comparison cancelled");
        let Source::Directory(child) = open_child(&directory, part)? else {
            bail!("The Windows reference contains a link or a non-folder ancestor");
        };
        directory = child;
    }
    let Source::File(file, size) = open_child(&directory, name)? else {
        bail!("The Windows reference is no longer a regular file");
    };
    Ok((file, size))
}

fn compared_remote_path(root: &str, relative: &str) -> Result<String> {
    let path = format!("{}/{}", root.trim_end_matches('/'), relative);
    ensure!(
        root.starts_with('/') && path.len() <= find::MAX_PATH_BYTES,
        "The remote file path is invalid or too long"
    );
    Ok(path)
}

impl Engine {
    pub(in crate::sftp) async fn capture_folder_comparison_side(
        &self,
        root: &str,
        sha256_paths: &[String],
        allow_missing_hash_paths: bool,
        scope: Option<&scope::FolderComparisonScope>,
        cancel: Option<&TransferCancel>,
    ) -> Result<FolderInventory> {
        let mut inventory = self.inventory_folder(root, scope, cancel, None).await?;
        inventory.sha256 = self
            .folder_inventory_sha256(&inventory, sha256_paths, allow_missing_hash_paths, cancel)
            .await?;
        Ok(inventory)
    }

    pub(in crate::sftp) async fn folder_inventory_sha256(
        &self,
        inventory: &FolderInventory,
        sha256_paths: &[String],
        allow_missing_hash_paths: bool,
        cancel: Option<&TransferCancel>,
    ) -> Result<BTreeMap<String, String>> {
        let mut sha256 = BTreeMap::new();
        for relative in sha256_paths {
            ensure!(
                valid_comparison_file_path(relative),
                "Choose a relative file path from the inventory"
            );
            let Some(expected) = inventory
                .entries
                .get(relative)
                .filter(|entry| entry.is_file())
            else {
                if allow_missing_hash_paths {
                    continue;
                }
                bail!("No regular file at {relative:?} in the captured folder");
            };
            let digest = self
                .folder_file_digest(&inventory.root, relative, cancel, Some(*expected))
                .await
                .with_context(|| format!("Could not verify SHA-256 of {relative:?}"))?;
            sha256.insert(relative.clone(), digest);
        }
        Ok(sha256)
    }

    pub(in crate::sftp) async fn read_compared_remote_content(
        &self,
        root: &str,
        relative: &str,
        mode: ComparedRemoteContent,
        cancel: Option<&TransferCancel>,
    ) -> Result<String> {
        ensure!(
            valid_comparison_file_path(relative),
            "Enter a relative file path from the comparison"
        );
        match mode {
            ComparedRemoteContent::Text => {
                let path = compared_remote_path(root, relative)?;
                self.read_scoped_preview_text(&path, cancel).await
            }
            ComparedRemoteContent::Sha256 => {
                self.folder_file_digest(root, relative, cancel, None).await
            }
        }
    }

    async fn folder_file_digest(
        &self,
        root: &str,
        relative: &str,
        cancel: Option<&TransferCancel>,
        expected: Option<FolderEntry>,
    ) -> Result<String> {
        let path = compared_remote_path(root, relative)?;
        let reply = self
            .remote_sha256_with_expected(
                &path,
                Some(FILE_VERIFICATION_LIMIT),
                cancel,
                true,
                expected,
            )
            .await?;
        reply["sha256"]
            .as_str()
            .map(str::to_owned)
            .context("Missing SHA-256 digest")
    }

    pub(in crate::sftp) async fn verify_compared_file(
        &self,
        reference_root: &str,
        reference_origin: FolderOrigin,
        current_root: &str,
        relative: &str,
        cancel: Option<&TransferCancel>,
    ) -> Result<VerifiedFolderFile> {
        ensure!(
            valid_comparison_file_path(relative),
            "Enter a relative file path from the comparison"
        );
        let reference_sha256 = match reference_origin {
            FolderOrigin::Remote => {
                self.folder_file_digest(reference_root, relative, cancel, None)
                    .await
            }
            FolderOrigin::Windows => {
                let root = PathBuf::from(reference_root);
                let relative = relative.to_owned();
                let cancel = cancel.cloned().unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    let (file, size) = open_windows_reference(&root, &relative, &cancel)?;
                    checksum::hash_local_handle(file, size, Some(FILE_VERIFICATION_LIMIT), &cancel)
                })
                .await?
            }
        }
        .context("Could not hash the reference file")?;
        let current_sha256 = self
            .folder_file_digest(current_root, relative, cancel, None)
            .await
            .context("Could not hash the current remote file")?;
        Ok(VerifiedFolderFile {
            reference_sha256,
            current_sha256,
        })
    }

    pub(in crate::sftp) async fn verify_saved_compared_file(
        &self,
        current_root: &str,
        relative: &str,
        reference_sha256: &str,
        expected_current: FolderEntry,
        cancel: Option<&TransferCancel>,
    ) -> Result<VerifiedFolderFile> {
        ensure!(
            valid_comparison_file_path(relative) && expected_current.is_file(),
            "Choose a paired regular file from the comparison"
        );
        let reference_sha256 = normalize_sha256(reference_sha256)?;
        let current_sha256 = self
            .folder_file_digest(current_root, relative, cancel, Some(expected_current))
            .await
            .context("Could not hash the current remote file")?;
        Ok(VerifiedFolderFile {
            reference_sha256,
            current_sha256,
        })
    }

    pub(in crate::sftp) async fn read_compared_folder_text(
        &self,
        reference_root: &str,
        reference_origin: FolderOrigin,
        current_root: &str,
        relative: &str,
        cancel: Option<&TransferCancel>,
    ) -> Result<ComparedFolderText> {
        ensure!(
            valid_comparison_file_path(relative),
            "Enter a relative file path from the comparison"
        );
        let current_path = compared_remote_path(current_root, relative)?;
        let reference = match reference_origin {
            FolderOrigin::Remote => {
                let path = compared_remote_path(reference_root, relative)?;
                self.read_scoped_preview_text(&path, cancel).await
            }
            FolderOrigin::Windows => {
                let root = PathBuf::from(reference_root);
                let relative = relative.to_owned();
                let cancel = cancel.cloned().unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    let (file, size) = open_windows_reference(&root, &relative, &cancel)?;
                    text_preview::preview_local_handle(file, size, &cancel)
                })
                .await?
            }
        }
        .context("Could not read the live reference file")?;
        let current = self
            .read_scoped_preview_text(&current_path, cancel)
            .await
            .context("Could not read the current remote file")?;
        Ok(ComparedFolderText { reference, current })
    }
}
