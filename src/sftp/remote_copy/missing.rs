//! Relay a reference-only file via two separately approved, bounded SFTP jobs.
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

    pub(in crate::sftp) async fn create_missing_file(
        &self,
        root: &str,
        relative: &str,
        bytes: &[u8],
        cancel: Option<&TransferCancel>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(
            bytes.len() as u64 <= MISSING_FILE_MAX_BYTES,
            "Copy limit is 32 MiB"
        );
        let path = checked_path(root, relative)?;
        let parent = self.missing_parent(root, &path, cancel).await?;
        self.require_new_name(&path).await?;
        let temporary = format!(
            "{}/.w11term-copy-{:032x}.tmp",
            parent.trim_end_matches('/'),
            rand::random::<u128>()
        );
        ensure!(
            temporary.len() <= find::MAX_PATH_BYTES,
            "The staging path is too long"
        );
        check_cancel(cancel)?;
        let output = self.open_copy_stage(&temporary, stage).await?;
        let write = async {
            self.missing_parent(root, &path, cancel).await?;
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
            self.missing_parent(root, &path, cancel).await?;
            let attrs = self.raw.lstat(&temporary).await?.attrs;
            ensure!(
                EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::File)
                    && attrs.size == Some(bytes.len() as u64),
                "The server did not stage a complete copy"
            );
            self.require_new_name(&path).await?;
            check_cancel(cancel)?;
            if let JobStage::StagedCopy { publishing, .. } = stage {
                *publishing = true;
            }
            // The v3 RENAME must refuse concurrent creators. Never use
            // posix-rename here, since that extension permits replacement.
            self.raw.rename(&temporary, &path).await?;
            Ok::<_, anyhow::Error>(())
        }
        .await;

        if let Err(error) = publish {
            if error.downcast_ref::<Error>().is_some_and(transport_error) {
                return Err(error);
            }
            // Do not follow a redirected parent even to clean up staging.
            let cleanup = async {
                self.missing_parent(root, &path, None).await?;
                self.raw.remove(&temporary).await?;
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
        Ok(json!({"path":path,"bytes":bytes.len()}))
    }
}
