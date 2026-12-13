use super::*;
use serde::de::DeserializeOwned;
use w11term::sftp::{
    TEXT_PREVIEW_MAX_BYTES,
    editor_deletion::{DeleteDirectory, DeleteFile, commit},
};

impl LocalTarget {
    pub(in crate::app::file_drawer) fn delete_archived(&self, path: &Path) -> Result<()> {
        let draft_path = path
            .parent()
            .filter(|work| work.file_name() == Some(OsStr::new(WORK_DIRECTORY)))
            .and_then(Path::parent)
            .filter(|draft| draft.parent() == Some(self.directory.as_path()))
            .context("Choose a registered archived copy for this SSH file")?;
        let draft_name = draft_path
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|name| draft_name(name))
            .context("Invalid archived working-copy folder name")?;
        let filename = path
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|name| self.names.contains(name))
            .context("Choose the registered working filename")?;
        let root_path = self
            .directory
            .parent()
            .context("The working-copy directory is unavailable")?;
        let (index_path, remote) = self
            .index
            .as_ref()
            .context("The working-copy index is unavailable")?;
        let index_name = index_path
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|_| index_path.parent() == Some(root_path.join("recent").as_path()))
            .context("The working-copy index directory is unavailable")?;

        let root = DeleteDirectory::open(root_path)?;
        let target = root.child(&self.digest, false)?;
        let draft = target.child(draft_name, true)?;
        let work = draft.child(WORK_DIRECTORY, true)?;
        let recent = root.child("recent", false)?;
        let index = recent.child(index_name, false)?;

        let archive = required_file(
            &draft,
            ARCHIVE_MARKER,
            "Archive this version before deleting it",
        )?;
        ensure!(
            archive.byte_len()? == 0,
            "Invalid working-copy archive marker"
        );
        let mut recovery =
            required_file(&draft, RECOVERY_RECORD, "The recovery record is missing")?;
        let record: RecoveryRecord =
            read_json(&mut recovery).context("Reading the working-copy recovery record")?;
        ensure!(
            record.version == RECOVERY_VERSION
                && record.target_sha256 == self.digest
                && record.filename == filename,
            "The recovery record does not match the selected working copy"
        );
        ensure!(
            record.original_sha256.len() == 64
                && record
                    .original_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "The recovery record has an invalid original fingerprint"
        );

        let index_marker = marker_name(&self.digest, draft_name);
        let mut marker = required_file(
            &index,
            &index_marker,
            "The working-copy index record is missing",
        )?;
        let registered: Record =
            read_json(&mut marker).context("Reading the working-copy index record")?;
        ensure!(
            registered.version == VERSION
                && registered.path == *remote
                && registered.draft == draft_name,
            "The working-copy index record does not match the selected version"
        );

        let working = work.file(filename)?;
        let mut original = draft.file(ORIGINAL_FILE)?;
        let mut deployed = draft.file(deployment::RECEIPT)?;
        let mut snapshot = draft.file(deployment::SNAPSHOT)?;
        if let Some(original) = &mut original {
            ensure!(
                sha256(&original.read_limited(TEXT_PREVIEW_MAX_BYTES)?) == record.original_sha256,
                "The saved original does not match its recovery record"
            );
        }
        if let Some(deployed) = &mut deployed {
            let receipt: deployment::Receipt =
                read_json(deployed).context("Reading the deployment receipt")?;
            let snapshot = snapshot
                .as_mut()
                .context("The deployed snapshot is missing")?;
            ensure!(
                sha256(&snapshot.read_limited(TEXT_PREVIEW_MAX_BYTES)?) == receipt.sha256,
                "The deployment snapshot does not match the recorded upload"
            );
        } else {
            ensure!(working.is_some(), "The registered working file is missing");
            if let Some(snapshot) = &mut snapshot {
                let text = snapshot.read_limited(TEXT_PREVIEW_MAX_BYTES)?;
                ensure!(
                    !text.contains(&0) && std::str::from_utf8(&text).is_ok(),
                    "The staged deployment snapshot is not UTF-8 text"
                );
            }
        }

        // Match the actual names to the held handles, including optional files
        // that could have appeared while validating the records.
        let mut expected = vec![WORK_DIRECTORY, ARCHIVE_MARKER, RECOVERY_RECORD];
        expected.extend(original.as_ref().map(|_| ORIGINAL_FILE));
        expected.extend(deployed.as_ref().map(|_| deployment::RECEIPT));
        expected.extend(snapshot.as_ref().map(|_| deployment::SNAPSHOT));
        draft.expect_entries(&expected)?;
        let working_name = working.as_ref().map(|_| filename);
        work.expect_entries(working_name.as_slice())?;

        let mut files = Vec::with_capacity(7);
        files.extend(original);
        if deployed.is_some() {
            files.extend(working);
            files.extend(snapshot);
        } else {
            files.extend(snapshot);
            files.extend(working);
        }
        files.extend(deployed);
        files.extend([recovery, archive, marker]);
        commit(files, [work, draft])
    }
}

fn required_file(directory: &DeleteDirectory, name: &str, missing: &str) -> Result<DeleteFile> {
    directory.file(name)?.with_context(|| missing.to_owned())
}

fn read_json<T: DeserializeOwned>(file: &mut DeleteFile) -> Result<T> {
    Ok(serde_json::from_slice(
        &file.read_limited(TEXT_PREVIEW_MAX_BYTES)?,
    )?)
}
