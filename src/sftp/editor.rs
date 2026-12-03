use super::*;
use russh_sftp::protocol::Packet;
use upload_directory::{Source, open_source};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_SHARE_READ};

pub(super) const POSIX_RENAME: &str = "posix-rename@openssh.com";

/// Export the bytes of a Windows SFTP editor copy to a new file.
pub fn export_editor_copy(source: &Path, destination: &Path) -> Result<()> {
    let Source::File(mut source, length) = open_source(source, FILE_READ_DATA, FILE_SHARE_READ)?
    else {
        bail!("Choose a regular saved editor copy");
    };
    export_editor_file(destination, move |staged| {
        ensure!(
            std::io::copy(&mut source, staged)? == length,
            "The saved editor copy changed while exporting"
        );
        Ok(())
    })
}

/// Export exact text already read from a verified deployment snapshot.
pub fn export_editor_text(text: &str, destination: &Path) -> Result<()> {
    export_editor_file(destination, |staged| {
        use std::io::Write;
        staged
            .write_all(text.as_bytes())
            .context("Writing the deployment snapshot")
    })
}

/// Write an SFTP editor export to a new Windows file with download marking.
pub fn export_editor_file(
    destination: &Path,
    write: impl FnOnce(&mut std::fs::File) -> Result<()>,
) -> Result<()> {
    ensure!(destination.is_absolute(), "Choose an absolute export path");
    let (parent, filename) = destination
        .parent()
        .zip(destination.file_name().and_then(|name| name.to_str()))
        .context("Choose a name for the exported copy")?;
    validate_download_name(filename)?;
    let mut staged =
        tempfile::NamedTempFile::new_in(parent).context("Staging the editor export")?;
    write(staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    apply_mark_of_the_web(staged.path())?;
    match staged.persist_noclobber(destination) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("Choose a new file name. The existing file was kept.")
        }
        Err(error) => Err(error.error).context("Publishing the editor export"),
    }
}

impl Engine {
    pub(super) async fn save_text(
        &self,
        path: &str,
        original: Option<&str>,
        text: &str,
        stage: &mut JobStage,
    ) -> Result<()> {
        ensure!(
            text.len() <= TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
            "Save supports UTF-8 text up to 256 KiB without NUL bytes"
        );
        let (parent, leaf) = path
            .rsplit_once('/')
            .context("Expected an absolute remote file path")?;
        ensure!(
            path.starts_with('/') && !path.contains('\0') && !matches!(leaf, "" | "." | ".."),
            "Expected an absolute remote file path"
        );
        let attributes = if let Some(original) = original {
            self.extension(POSIX_RENAME, "1")
                .context("This server cannot replace a file atomically; use Save as")?;
            self.check_original(path, original).await?;
            Some(self.editor_attributes(path).await?)
        } else {
            self.require_new_name(path).await?;
            None
        };

        let temporary = format!("{parent}/.w11term-edit-{:032x}.tmp", rand::random::<u128>());
        *stage = JobStage::EditorSave {
            temporary: temporary.clone(),
            publishing: false,
        };
        let handle = self
            .raw
            .open(
                &temporary,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                FileAttributes {
                    permissions: Some(0o600),
                    ..FileAttributes::empty()
                },
            )
            .await?
            .handle;
        let prepared = self
            .write_editor_file(&handle, text, attributes.as_ref())
            .await;
        let closed = self.raw.close(handle).await;
        let published: Result<()> = async {
            closed?;
            prepared?;
            if let (Some(original), Some(attributes)) = (original, attributes) {
                // A same-length change can happen inside one SFTP timestamp tick.
                // Compare the actual file immediately before dispatching the rename.
                self.check_original(path, original).await?;
                let current = self.editor_attributes(path).await?;
                ensure!(current.uid == attributes.uid && current.gid == attributes.gid
                    && current.permissions == attributes.permissions,
                    "Remote file permissions or ownership changed; save your draft under another name");
            } else {
                self.require_new_name(path).await?;
            }
            if let JobStage::EditorSave { publishing, .. } = stage { *publishing = true; }
            if original.is_some() {
                self.replace_staged_file(&temporary, path).await?;
            } else {
                // Standard SFTP v3 RENAME requires that the new name is absent.
                self.raw.rename(&temporary, path).await?;
            }
            Ok(())
        }.await;
        if let Err(error) = &published {
            if error.downcast_ref::<Error>().is_some_and(transport_error) {
                // A lost acknowledgement cannot establish who now owns either path.
                return published;
            }
            self.raw.remove(&temporary).await.with_context(|| {
                format!("Save failed ({error:#}); could not remove temporary file {temporary}")
            })?;
        }
        *stage = JobStage::Ordinary;
        published
    }

    pub(super) async fn replace_staged_file(&self, temporary: &str, path: &str) -> Result<()> {
        let payload = russh_sftp::ser::to_bytes(&(temporary, path))?;
        match self.raw.extended(POSIX_RENAME, payload.to_vec()).await? {
            Packet::Status(status) if status.status_code == StatusCode::Ok => Ok(()),
            Packet::Status(status) => Err(Error::Status(status).into()),
            _ => Err(Error::UnexpectedPacket.into()),
        }
    }

    pub(super) async fn require_new_name(&self, path: &str) -> Result<()> {
        match self.raw.lstat(path).await {
            Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(()),
            Err(error) => Err(error.into()),
            Ok(_) => bail!("An entry already exists at {path}; choose another name"),
        }
    }

    async fn check_original(&self, path: &str, original: &str) -> Result<()> {
        ensure!(
            self.read_preview_text(path, None).await? == original,
            "The remote file changed since it was opened. Refresh and merge your draft or save it under another name."
        );
        Ok(())
    }

    async fn editor_attributes(&self, path: &str) -> Result<FileAttributes> {
        let attrs = self.raw.lstat(path).await?.attrs;
        ensure!(
            EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::File),
            "The remote entry is no longer a regular file"
        );
        Ok(attrs)
    }

    async fn write_editor_file(
        &self,
        handle: &str,
        text: &str,
        attrs: Option<&FileAttributes>,
    ) -> Result<()> {
        let mut offset = 0;
        for chunk in text.as_bytes().chunks(self.write_size) {
            self.raw.write(handle, offset, chunk.to_vec()).await?;
            offset += chunk.len() as u64;
        }
        if let Some(original) = attrs {
            self.apply_staged_attributes(handle, original, 0o7777)
                .await?;
        }
        if self.extension(extensions::FSYNC, "1").is_ok() {
            self.raw.fsync(handle).await?;
        }
        Ok(())
    }

    pub(super) async fn apply_staged_attributes(
        &self,
        handle: &str,
        original: &FileAttributes,
        mode_mask: u32,
    ) -> Result<()> {
        // Apply ownership before mode: chown can clear set-id bits.
        let temp = self.raw.fstat(handle).await?.attrs;
        if let (Some(uid), Some(gid)) = (original.uid, original.gid)
            && (temp.uid != Some(uid) || temp.gid != Some(gid))
        {
            self.raw
                .fsetstat(
                    handle,
                    FileAttributes {
                        uid: Some(uid),
                        gid: Some(gid),
                        ..FileAttributes::empty()
                    },
                )
                .await
                .context("Preserving remote file ownership")?;
        }
        self.raw
            .fsetstat(
                handle,
                FileAttributes {
                    permissions: original.permissions.map(|mode| mode & mode_mask),
                    ..FileAttributes::empty()
                },
            )
            .await
            .context("Preserving remote file permissions")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn export_keeps_the_exact_bytes_and_marks_a_new_file_without_replacing_it() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("working copy.txt");
        let output = directory.path().join("recovered 雪.txt");
        let original = b"\xff\xfeline\0\r\nlast";
        fs::write(&source, original)?;
        export_editor_copy(&source, &output)?;
        assert_eq!(fs::read(&output)?, original);
        let mut stream = output.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        assert!(fs::read_to_string(&stream)?.contains("ZoneId=3"));

        fs::write(&source, b"later revision")?;
        assert!(export_editor_copy(&source, &output).is_err());
        assert_eq!(fs::read(&output)?, original);
        assert_eq!(fs::read(&source)?, b"later revision");
        assert_eq!(fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }
}
