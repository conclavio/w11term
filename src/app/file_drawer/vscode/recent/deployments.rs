use super::*;

#[derive(Default)]
pub(in crate::app::file_drawer) struct DeploymentMatch {
    pub newest: Option<CopyEntry>,
    pub limited: bool,
}

impl LocalTarget {
    pub(in crate::app::file_drawer) fn match_deployment(
        &self,
        current: &str,
    ) -> Result<DeploymentMatch> {
        let metadata = match fs::symlink_metadata(&self.directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(DeploymentMatch::default());
            }
            Err(error) => return Err(error).context("Reading the deployment history"),
        };
        ensure!(
            metadata.is_dir() && !reparse_point(&metadata),
            "The deployment history must be a regular directory"
        );
        let mut matches = DeploymentMatch::default();
        let hash = sha256(current.as_bytes());
        let mut drafts = fs::read_dir(&self.directory)?;
        for draft in drafts.by_ref().take(COPY_SCAN_LIMIT) {
            let Ok(draft) = draft else { continue };
            let draft = draft.path();
            let Ok(record) = registered_record(&draft, &self.digest, &self.filename) else {
                continue;
            };
            let Ok(Some(receipt)) = deployment::receipt(&draft) else {
                continue;
            };
            let path = draft.join(WORK_DIRECTORY).join(&record.filename);
            if receipt.sha256 != hash
                || matches.newest.as_ref().is_some_and(|entry| {
                    (entry.deployed_at, &entry.path) >= (Some(receipt.acknowledged_at), &path)
                })
            {
                continue;
            }
            if !deployment::checked_snapshot(&draft, &receipt.sha256)
                .is_ok_and(|snapshot| snapshot == current)
            {
                continue;
            }
            let Ok(archived) = archived_copy(&draft) else {
                continue;
            };
            let stored = deployment::stored_path(&draft, &path, Some(&receipt));
            let Ok(metadata) = working_metadata(&stored) else {
                continue;
            };
            let mut entry = CopyEntry::from_metadata(
                path,
                &metadata,
                CopyAction::Local,
                record.name,
                Some(receipt.acknowledged_at),
            );
            entry.archived = archived;
            matches.newest = Some(entry);
        }
        matches.limited = drafts.next().is_some();
        Ok(matches)
    }
}
