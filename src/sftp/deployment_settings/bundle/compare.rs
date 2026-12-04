use super::{Inspection, inspect};
use crate::sftp::TransferCancel;
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct Comparison {
    pub before: Inspection,
    pub after: Inspection,
    pub changes: Changes,
    pub identical: bool,
}

#[derive(Serialize)]
pub struct Changes {
    pub remote_folder: bool,
    pub timeout: bool,
    pub baseline_archive: bool,
    pub policy_file: bool,
    pub policy_criteria: bool,
    pub earlier_evidence: EarlierChange,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EarlierChange {
    Absent,
    Same,
    Added,
    Removed,
    Replaced,
}

/// Compare the verified settings and payloads from two deployment packages.
pub fn compare(before: &Path, after: &Path, cancel: &TransferCancel) -> Result<Comparison> {
    let before = inspect(before, cancel).context("Verifying the before package")?;
    let after = inspect(after, cancel).context("Verifying the after package")?;
    let earlier_evidence = match (
        before.sha256.earlier_evidence.as_deref(),
        after.sha256.earlier_evidence.as_deref(),
    ) {
        (None, None) => EarlierChange::Absent,
        (None, Some(_)) => EarlierChange::Added,
        (Some(_), None) => EarlierChange::Removed,
        (Some(before), Some(after)) if before == after => EarlierChange::Same,
        (Some(_), Some(_)) => EarlierChange::Replaced,
    };
    let changes = Changes {
        remote_folder: before.current_root != after.current_root,
        timeout: before.timeout_seconds != after.timeout_seconds,
        baseline_archive: before.sha256.baseline != after.sha256.baseline,
        policy_file: before.sha256.policy != after.sha256.policy,
        policy_criteria: before.check.policy.criteria != after.check.policy.criteria,
        earlier_evidence,
    };
    let identical = !changes.remote_folder
        && !changes.timeout
        && !changes.baseline_archive
        && !changes.policy_file
        && !changes.policy_criteria
        && matches!(
            earlier_evidence,
            EarlierChange::Absent | EarlierChange::Same
        );
    Ok(Comparison {
        before,
        after,
        changes,
        identical,
    })
}
