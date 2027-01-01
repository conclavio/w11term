//! Check the destination, then relay a reference-only file using bounded SFTP jobs.
use super::*;

fn checked_path(root: &str, relative: &str) -> Result<String> {
    ensure!(
        valid_folder_comparison_root(root) && valid_comparison_file_path(relative),
        "Choose a relative file from a canonical folder comparison"
    );
    let path = format!("{}/{relative}", root.trim_end_matches('/'));
    ensure!(
        path.len() <= find::MAX_PATH_BYTES,
        "The remote file path is too long"
    );
    Ok(path)
}

fn check_cancel(cancel: Option<&TransferCancel>) -> Result<()> {
    ensure!(
        !cancel.is_some_and(TransferCancel::is_cancelled),
        "Copy cancelled"
    );
    Ok(())
}

impl Engine {
    // REALPATH also checks the server's spelling of the reviewed root. Check
    // each component with LSTAT: some servers only normalize REALPATH lexically.
    async fn missing_parent<'a>(
        &self,
        root: &str,
        path: &'a str,
        cancel: Option<&TransferCancel>,
    ) -> Result<&'a str> {
        check_cancel(cancel)?;
        let (parent, _) = self.checked_source_folder(path).await?;
        if root != parent {
            self.check_entry_parent(root).await?;
        }
        for folder in folder_comparison::scope::path_prefixes(parent).filter(|p| !p.is_empty()) {
            check_cancel(cancel)?;
            let attrs = self
                .raw
                .lstat(folder)
                .await
                .context("The containing folder must already exist")?
                .attrs;
            ensure!(
                EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::Directory),
                "A containing folder is a link or could not be verified"
            );
        }
        check_cancel(cancel)?;
        Ok(parent)
    }

    pub(in crate::sftp) async fn read_missing_source(
        &self,
        root: &str,
        relative: &str,
        size: u64,
        mtime: Option<u32>,
        cancel: Option<&TransferCancel>,
    ) -> Result<Vec<u8>> {
        ensure!(size <= MISSING_FILE_MAX_BYTES, "Copy limit is 32 MiB");
        let path = checked_path(root, relative)?;
        self.missing_parent(root, &path, cancel).await?;
        let before = self.copy_source_attributes(&path).await?;
        ensure!(
            before.size == Some(size) && mtime.is_none_or(|time| before.mtime == Some(time)),
            "Source size or modification time changed since the folder scan"
        );
        check_cancel(cancel)?;
        let handle = self
            .raw
            .open(&path, OpenFlags::READ, FileAttributes::empty())
            .await?
            .handle;
        let read = async {
            // SFTP v3 has no no-follow OPEN. Recheck the path and the
            // opened handle before accepting any bytes from this endpoint.
            self.missing_parent(root, &path, cancel).await?;
            let opened = self.copy_source_attributes(&path).await?;
            ensure!(
                before.size == opened.size && before.mtime == opened.mtime,
                "The source changed while opening it"
            );
            if let Some(attrs) = self.copy_handle_attributes(&handle).await? {
                verify_source(&before, &attrs)?;
            }
            let mut bytes = Vec::with_capacity(size as usize);
            let count = self
                .read_contents(
                    &handle,
                    &mut bytes,
                    0,
                    Some((size, "the reviewed source size")),
                    cancel,
                    |_, _| Ok(()),
                )
                .await?;
            check_cancel(cancel)?;
            ensure!(count == size, "The source changed size during copy");
            if let Some(attrs) = self.copy_handle_attributes(&handle).await? {
                verify_source(&before, &attrs)?;
            }
            Ok::<_, anyhow::Error>(bytes)
        }
        .await;
        self.raw.close(handle).await?;
        let bytes = read?;
        self.missing_parent(root, &path, cancel).await?;
        let after = self.copy_source_attributes(&path).await?;
        ensure!(
            before.size == after.size && before.mtime == after.mtime,
            "The source changed during copy"
        );
        check_cancel(cancel)?;
        Ok(bytes)
    }

    /// Only descendants of an existing root can be created. Never probe
    /// through a missing ancestor or interpret a permission error as absence.
    pub(in crate::sftp) async fn check_missing_folders(
        &self,
        root: &str,
        relative: &str,
        cancel: Option<&TransferCancel>,
    ) -> Result<Vec<String>> {
        let path = checked_path(root, relative)?;
        let prefixes = relative.match_indices('/').map(|(end, _)| &relative[..end]);
        ensure!(
            prefixes.clone().count() <= find::MAX_DEPTH + 1,
            "Too many containing folders"
        );
        let first = relative.split('/').next().unwrap();
        self.missing_parent(root, &checked_path(root, first)?, cancel)
            .await?;
        let mut folders = Vec::new();
        for prefix in prefixes {
            if folders.is_empty() {
                check_cancel(cancel)?;
                let folder = checked_path(root, prefix)?;
                match self.raw.lstat(&folder).await {
                    Ok(reply) => {
                        ensure!(
                            EntryKind::from_permissions(reply.attrs.permissions)
                                == Some(EntryKind::Directory),
                            "A containing folder is a link, a file or could not be verified"
                        );
                        self.check_entry_parent(&folder).await?;
                        continue;
                    }
                    Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => {}
                    Err(error) => return Err(error.into()),
                }
            }
            folders.push(prefix.to_string());
        }
        if folders.is_empty() {
            self.missing_parent(root, &path, cancel).await?;
            self.require_new_name(&path).await?;
        }
        check_cancel(cancel)?;
        Ok(folders)
    }

    pub(in crate::sftp) async fn create_missing_file(
        &self,
        root: &str,
        relative: &str,
        folders: &[String],
        bytes: &[u8],
        cancel: Option<&TransferCancel>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(
            bytes.len() as u64 <= MISSING_FILE_MAX_BYTES,
            "Copy limit is 32 MiB"
        );
        let path = checked_path(root, relative)?;
        let (parent, _) = path
            .rsplit_once('/')
            .context("Missing destination folder")?;
        let temporary = format!(
            "{}/.w11term-copy-{:032x}.tmp",
            parent.trim_end_matches('/'),
            rand::random::<u128>()
        );
        ensure!(
            temporary.len() <= find::MAX_PATH_BYTES,
            "The staging path is too long"
        );
        if !folders.is_empty() {
            let current = self.check_missing_folders(root, relative, cancel).await?;
            ensure!(
                current == folders,
                "The missing folders changed. Review the destination again."
            );
        }
        let mut created = 0;
        let copy = async {
            for folder in folders {
                let destination = checked_path(root, folder)?;
                self.missing_parent(root, &destination, cancel).await?;
                self.require_new_name(&destination).await?;
                check_cancel(cancel)?;
                // MKDIR itself must succeed. Never adopt a racing creator's directory.
                *stage = JobStage::AwaitingStatus("Check the reviewed folders before retrying. Folder creation may have succeeded.");
                self.raw.mkdir(&destination, FileAttributes {
                    permissions: Some(0o700),
                    ..FileAttributes::empty()
                }).await.with_context(|| format!("Could not confirm creation of folder {folder}"))?;
                created += 1;
            }
            self.publish_missing_file(root, &path, &temporary, bytes, cancel, stage).await
        }.await;
        // SFTP v3 cannot identify a directory after a rename or a disconnect.
        // Never delete folders by path on a failed copy.
        if created > 0 {
            copy.with_context(|| {
                let last = &folders[created - 1];
                if created == 1 {
                    format!("Created folder {last}. Check the destination before retrying.")
                } else {
                    format!("Created {created} folders through {last}. Check the destination before retrying.")
                }
            })?;
        } else {
            copy?;
        }
        Ok(json!({"path":path,"bytes":bytes.len(),"folders":folders}))
    }

    async fn publish_missing_file(
        &self,
        root: &str,
        path: &str,
        temporary: &str,
        bytes: &[u8],
        cancel: Option<&TransferCancel>,
        stage: &mut JobStage,
    ) -> Result<()> {
        self.missing_parent(root, path, cancel).await?;
        self.require_new_name(path).await?;
        check_cancel(cancel)?;
        let output = self.open_copy_stage(temporary, stage).await?;
        let write = async {
            self.missing_parent(root, path, cancel).await?;
            let mut offset = 0u64;
            for chunk in bytes.chunks(self.write_size) {
                check_cancel(cancel)?;
                self.raw.write(&output, offset, chunk.to_vec()).await?;
                offset += chunk.len() as u64;
            }
            check_cancel(cancel)?;
            if self.extension(extensions::FSYNC, "1").is_ok() {
                self.raw.fsync(&output).await?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;

        let publish = async {
            self.raw.close(output).await?;
            write?;
            self.missing_parent(root, path, cancel).await?;
            let attrs = self.raw.lstat(temporary).await?.attrs;
            ensure!(
                EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::File)
                    && attrs.size == Some(bytes.len() as u64),
                "The server did not stage a complete copy"
            );
            self.require_new_name(path).await?;
            check_cancel(cancel)?;
            if let JobStage::StagedCopy { publishing, .. } = stage {
                *publishing = true;
            }
            // The v3 RENAME must refuse concurrent creators. Never use
            // posix-rename here, since that extension permits replacement.
            self.raw.rename(temporary, path).await?;
            Ok::<_, anyhow::Error>(())
        }
        .await;

        if let Err(error) = publish {
            if error.downcast_ref::<Error>().is_some_and(transport_error) {
                return Err(error);
            }
            // Do not follow a redirected parent even to clean up staging.
            let cleanup = async {
                self.missing_parent(root, path, None).await?;
                self.raw.remove(temporary).await?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            cleanup.with_context(|| {
                format!("Copy failed ({error:#}); could not remove temporary file {temporary}")
            })?;
            *stage = JobStage::Ordinary;
            return Err(error);
        }
        *stage = JobStage::Ordinary;
        Ok(())
    }
}
