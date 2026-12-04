use super::{Inspection, inspect_with_inventory};
use crate::sftp::TransferCancel;
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::Path;

mod assessment;
mod baseline;
mod markdown;
mod policy;
pub use assessment::{PolicyAssessment, PolicyAssessmentStatus, PolicyFinding};
pub use baseline::{
    BaselineChanges, PathChange as BaselinePathChange, Sha256Change as BaselineSha256Change,
};
pub use policy::{PolicyChanges, ValueChange};

#[derive(Serialize)]
pub struct Comparison {
    pub before: Inspection,
    pub after: Inspection,
    pub changes: Changes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_changes: Option<PolicyChanges>,
    pub policy_assessment: PolicyAssessment,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_changes: Option<BaselineChanges>,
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
    let (before, before_inventory) =
        inspect_with_inventory(before, cancel).context("Verifying the before package")?;
    let (after, after_inventory) =
        inspect_with_inventory(after, cancel).context("Verifying the after package")?;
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
    let policy_changes =
        PolicyChanges::between(&before.check.policy.criteria, &after.check.policy.criteria);
    let policy_assessment =
        PolicyAssessment::between(&before.check.policy.criteria, &after.check.policy.criteria);
    let changes = Changes {
        remote_folder: before.current_root != after.current_root,
        timeout: before.timeout_seconds != after.timeout_seconds,
        baseline_archive: before.sha256.baseline != after.sha256.baseline,
        policy_file: before.sha256.policy != after.sha256.policy,
        policy_criteria: policy_changes.is_some(),
        earlier_evidence,
    };
    let baseline_changes = changes
        .baseline_archive
        .then(|| BaselineChanges::between(&before_inventory, &after_inventory, cancel))
        .transpose()?;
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
        policy_changes,
        policy_assessment,
        baseline_changes,
        identical,
    })
}
