use super::{DeploymentCheckInputs, DeploymentCheckSettings};
use crate::sftp::{
    FolderInventory, TransferCancel,
    deployment_evidence::{
        Reference,
        compare::{EarlierInputVerification, EarlierRun, Match},
    },
    folder_check::{DeploymentPolicy, SourceIssue},
    open_folder_reference_input, open_policy_input,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Serialize)]
pub struct DeploymentSettingsVerification {
    pub ready: bool,
    pub baseline: Reference,
    pub policy: DeploymentPolicy,
    pub source_issues: Vec<DeploymentSettingsSourceIssue>,
    pub missing_baseline_sha256: Vec<String>,
    pub earlier_comparison: Option<EarlierInputVerification>,
}

#[derive(Serialize)]
pub struct DeploymentSettingsSourceIssue {
    pub side: &'static str,
    pub field: &'static str,
    pub expected: String,
    pub recorded: Option<String>,
}

impl From<SourceIssue<'_>> for DeploymentSettingsSourceIssue {
    fn from(issue: SourceIssue<'_>) -> Self {
        Self {
            side: issue.side,
            field: issue.field,
            expected: issue.expected.to_owned(),
            recorded: issue.recorded,
        }
    }
}

impl DeploymentCheckSettings {
    /// Verify the inputs referenced by saved settings without a live SSH target.
    pub fn verify(&self, cancel: &TransferCancel) -> Result<DeploymentSettingsVerification> {
        self.clone().into_inputs(true).verify(cancel)
    }
}

impl DeploymentCheckInputs {
    pub fn verify(&self, cancel: &TransferCancel) -> Result<DeploymentSettingsVerification> {
        self.verify_with_inventory(cancel).map(|(check, _)| check)
    }

    pub(super) fn verify_with_inventory(
        &self,
        cancel: &TransferCancel,
    ) -> Result<(DeploymentSettingsVerification, FolderInventory)> {
        self.validate()?;
        ensure!(
            !cancel.is_cancelled(),
            "Stopped verifying deployment settings"
        );
        let (inventory, digest) =
            open_folder_reference_input(&self.reference_file).with_context(|| {
                format!(
                    "Opening folder reference {}",
                    self.reference_file.value().display()
                )
            })?;
        let baseline = Reference::from_saved_inventory(&inventory, digest)?;
        let criteria = open_policy_input(&self.policy_file)?;
        let source_issues: Vec<_> = [
            SourceIssue::check(
                "reference",
                "path",
                criteria.reference.root.as_deref(),
                Some(&baseline.path),
            ),
            SourceIssue::check(
                "reference",
                "ssh_destination",
                criteria.reference.destination.as_deref(),
                baseline.ssh_destination.as_deref(),
            ),
            SourceIssue::check(
                "current",
                "path",
                criteria.current.root.as_deref(),
                Some(&self.current_root),
            ),
        ]
        .into_iter()
        .flatten()
        .map(DeploymentSettingsSourceIssue::from)
        .collect();
        let missing_baseline_sha256: Vec<_> = criteria
            .require_matching_sha256
            .iter()
            .filter(|path| !inventory.sha256.contains_key(*path))
            .cloned()
            .collect();
        let earlier_comparison = self
            .earlier_evidence
            .as_ref()
            .map(|input| {
                EarlierRun::open_input(input, cancel)
                    .map(|earlier| earlier.verify_inputs(&baseline, &criteria, &self.current_root))
            })
            .transpose()?;
        let ready = source_issues.is_empty()
            && missing_baseline_sha256.is_empty()
            && earlier_comparison.as_ref().is_none_or(|earlier| {
                earlier.baseline_match == Match::Same
                    && earlier.policy_match == Match::Same
                    && earlier.eligible_reports > 0
            });
        ensure!(
            !cancel.is_cancelled(),
            "Stopped verifying deployment settings"
        );
        Ok((
            DeploymentSettingsVerification {
                ready,
                baseline,
                policy: DeploymentPolicy::new(self.policy_file.value(), criteria),
                source_issues,
                missing_baseline_sha256,
                earlier_comparison,
            },
            inventory,
        ))
    }
}
