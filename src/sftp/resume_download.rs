use super::*;
use std::{fs::File, os::windows::io::AsRawHandle};
use windows::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, HANDLE},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
        GetFileInformationByHandle, SetFileInformationByHandle,
    },
};

mod checkpoint_security;

pub(super) struct ResumeDownload {
    pub(super) path: PathBuf,
    destination: PathBuf,
    parent: File,
}

#[cfg(test)]
mod security_tests;

impl ResumeDownload {
    pub(super) fn open(local: &Path, digest: &str) -> Result<(Self, File)> {
        let name = local
            .file_name()
            .and_then(|name| name.to_str())
            .context("Resumable downloads require a Windows filename")?;
        validate_download_name(name)?;
        let parent = local
            .parent()
            .context("local destination has no parent")?
            .canonicalize()?;
        let pin = directory::pin_directory(&parent, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
        let mut key = Sha256::new();
        key.update(digest);
        key.update(name);
        let path = parent.join(format!(".w11term-download-{}.part", digest_hex(key)));
        let security = checkpoint_security::CheckpointSecurity::new()?;
        let file = security.open(&path).map_err(|error| {
            let recovery = if error.code() == ERROR_SHARING_VIOLATION.to_hresult() {
                "Wait for the file to become available before retrying"
            } else {
                "Move an unusable checkpoint aside, choose a destination with Windows ACL support, or download without resume"
            };
            anyhow::Error::new(error)
                .context(format!("Could not open partial download {}. {recovery}", path.display()))
        })?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // Inspect the exact file that will receive data with write/delete sharing disabled.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
        ensure!(
            info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0
                == 0
                && info.nNumberOfLinks == 1,
            "Partial download is not an ordinary single-link file: {}",
            path.display()
        );
        security.verify(&file).with_context(|| {
            format!(
                "Unsafe partial download {}. Move the checkpoint aside, choose a destination with Windows ACL support, or download without resume",
                path.display()
            )
        })?;
        apply_mark_of_the_web(&path)?;
        Ok((
            Self {
                path,
                destination: parent.join(name),
                parent: pin,
            },
            file,
        ))
    }

    pub(super) fn publish(self, file: File, overwrite: bool) -> Result<()> {
        let name = self
            .destination
            .file_name()
            .and_then(|name| name.to_str())
            .context("Resumable downloads require a Windows filename")?;
        crate::local_files::rename_by_handle(&file, &self.parent, name, overwrite).with_context(
            || {
                format!(
                    "publishing {} (partial download kept at {})",
                    self.destination.display(),
                    self.path.display()
                )
            },
        )
    }

    pub(super) fn discard(self, file: File) -> Result<()> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        }
        .with_context(|| format!("removing invalid partial download {}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn holds_checkpoint_exclusively_and_publishes_with_windows_download_mark() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("test 雪.bin");
        let digest = "a".repeat(64);
        let (checkpoint, mut file) = ResumeDownload::open(&destination, &digest).unwrap();
        file.write_all(b"prefix").unwrap();
        assert!(ResumeDownload::open(&destination, &digest).is_err());
        drop(file);
        drop(checkpoint);
        fs::write(&destination, "existing").unwrap();
        let (checkpoint, file) = ResumeDownload::open(&destination, &digest).unwrap();
        let partial = checkpoint.path.clone();
        assert!(checkpoint.publish(file, false).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        let (checkpoint, file) = ResumeDownload::open(&destination, &digest).unwrap();
        checkpoint.publish(file, true).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"prefix");
        assert!(!partial.exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("test 雪.bin:Zone.Identifier")).unwrap(),
            "[ZoneTransfer]\r\nZoneId=3\r\n"
        );
    }

    #[test]
    fn resume_publication_uses_only_the_leaf_under_the_pinned_parent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let selected = dir.path().join("selected");
        let other = dir.path().join("other");
        fs::create_dir(&selected)?;
        fs::create_dir(&other)?;
        let destination = selected.join("report.txt");
        let (mut checkpoint, mut file) = ResumeDownload::open(&destination, &"a".repeat(64))?;
        file.write_all(b"resumed")?;
        // The retained path is for reporting. A stale prefix must never choose
        // the publication directory, including when replacement is requested.
        checkpoint.destination = other.join("report.txt");
        fs::write(&checkpoint.destination, b"existing")?;
        checkpoint.publish(file, true)?;
        assert_eq!(fs::read(destination)?, b"resumed");
        assert_eq!(fs::read(other.join("report.txt"))?, b"existing");
        Ok(())
    }

    #[test]
    fn refuses_a_checkpoint_hardlinked_to_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("download.bin");
        let digest = "a".repeat(64);
        let (checkpoint, file) = ResumeDownload::open(&destination, &digest).unwrap();
        let original = dir.path().join("other.bin");
        drop(file);
        fs::hard_link(&checkpoint.path, &original).unwrap();
        assert!(ResumeDownload::open(&destination, &digest).is_err());
    }
}
