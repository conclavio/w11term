use super::{
    Manifest, ToolRolloutReport,
    rollout::{approval, write_binding},
};
use crate::{
    options::{SshOptions, ToolSync},
    profiles::{CatalogEdit, ProfileStore, receipt},
    sftp::{digest_hex, normalize_sha256},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Receipt {
    #[serde(flatten)]
    payload: ReceiptPayload,
    receipt_authentication: Option<receipt::Seal>,
}

#[derive(Deserialize, Serialize)]
struct ReceiptPayload {
    profiles_path: PathBuf,
    candidate_path: PathBuf,
    candidate_manifest_sha256: String,
    applied: bool,
    changed_profiles: usize,
    profiles: Vec<ReceiptProfile>,
}

#[derive(Deserialize, Serialize)]
struct ReceiptProfile {
    profile: String,
    previous: ToolSync,
    next_pin: Option<String>,
    changed: bool,
}

impl Receipt {
    fn load(path: &Path) -> Result<ReceiptPayload> {
        receipt::read::<Self>(path, "SSH tool")?.verify()
    }

    fn verify(self) -> Result<ReceiptPayload> {
        self.payload.check_applied()?;
        receipt::verify(
            receipt::Kind::Tool,
            &self.payload,
            self.receipt_authentication.as_ref(),
        )?;
        self.payload.checked()
    }
}

impl ReceiptPayload {
    fn from_report(report: &ToolRolloutReport) -> Self {
        Self {
            profiles_path: report.profiles_path.clone(),
            candidate_path: report.candidate_path.clone(),
            candidate_manifest_sha256: report.candidate_manifest_sha256.clone(),
            applied: report.applied,
            changed_profiles: report.changed_profiles,
            profiles: report
                .profiles
                .iter()
                .map(|entry| ReceiptProfile {
                    profile: entry.profile.clone(),
                    previous: entry.previous.clone(),
                    next_pin: entry.next_pin.clone(),
                    changed: entry.changed,
                })
                .collect(),
        }
    }

    fn check_applied(&self) -> Result<()> {
        ensure!(
            self.applied,
            "Choose the reply from an applied SSH tool rollout"
        );
        Ok(())
    }

    fn checked(mut self) -> Result<Self> {
        self.check_applied()?;
        ensure!(
            self.profiles_path.is_absolute() && self.candidate_path.is_absolute(),
            "The rollout receipt must identify the original catalog and candidate manifest paths"
        );
        ensure!(
            normalize_sha256(&self.candidate_manifest_sha256)? == self.candidate_manifest_sha256,
            "Invalid candidate digest in the rollout receipt"
        );
        self.profiles
            .sort_unstable_by(|a, b| a.profile.cmp(&b.profile));
        ensure!(
            self.profiles
                .windows(2)
                .all(|pair| pair[0].profile != pair[1].profile),
            "A profile appears more than once in the receipt"
        );
        self.profiles.retain(|entry| entry.changed);
        ensure!(
            !self.profiles.is_empty(),
            "The rollout did not change any profiles"
        );
        ensure!(
            self.changed_profiles == self.profiles.len(),
            "The rollout receipt's changed profile count does not match its entries"
        );
        for entry in &self.profiles {
            let previous = &entry.previous;
            let expected = previous
                .manifest_pin()?
                .map(|_| self.candidate_manifest_sha256.as_str());
            let next = entry
                .next_pin
                .as_deref()
                .map(normalize_sha256)
                .transpose()?;
            ensure!(
                next.as_deref() == expected,
                "The receipt changes the pin policy or candidate pin for {}",
                entry.profile
            );
            ensure!(
                previous.bundle.is_absolute() || previous.bundle.as_os_str().is_empty(),
                "Invalid previous manifest path for {}",
                entry.profile
            );
            ensure!(
                previous.bundle != self.candidate_path
                    || previous.manifest_sha256 != entry.next_pin,
                "The receipt marks an unchanged profile as updated"
            );
        }
        Ok(self)
    }
}

#[derive(Serialize)]
pub struct ToolRollbackProfile {
    pub profile: String,
    pub current: ToolSync,
    pub restore: ToolSync,
    pub current_manifest_sha256: Option<String>,
    pub restored_manifest_sha256: Option<String>,
    pub restore_status: ToolRestoreStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolRestoreStatus {
    ManifestUnavailable,
    FollowsFile,
    MatchesPin,
    PinMismatch,
    ScopeMismatch,
}

#[derive(Serialize)]
pub struct ToolRollbackReport {
    pub profiles_path: PathBuf,
    pub profiles: Vec<ToolRollbackProfile>,
    pub changed_profiles: usize,
    pub applied: bool,
    pub review: String,
}

fn observe<'a>(
    settings: &ToolSync,
    manifests: &'a mut HashMap<PathBuf, Option<Manifest>>,
) -> Option<&'a Manifest> {
    manifests
        .entry(settings.bundle.clone())
        .or_insert_with(|| Manifest::load(&settings.bundle).ok())
        .as_ref()
}

fn plan(
    receipt: &ReceiptPayload,
    profiles: &BTreeMap<String, SshOptions>,
) -> Result<Vec<ToolRollbackProfile>> {
    use ToolRestoreStatus::*;
    let mut manifests = HashMap::new();
    receipt
        .profiles
        .iter()
        .map(|entry| {
            let options = profiles
                .get(&entry.profile)
                .with_context(|| format!("SSH profile {} was not found", entry.profile))?;
            let current =
                approval(options).with_context(|| format!("SSH profile {}", entry.profile))?;
            let mut expected = entry.previous.clone();
            expected.bundle.clone_from(&receipt.candidate_path);
            expected.manifest_sha256.clone_from(&entry.next_pin);
            ensure!(
                current == &expected,
                "The SSH tool approval for {} no longer matches the applied rollout",
                entry.profile
            );
            let current_manifest_sha256 =
                observe(current, &mut manifests).map(|manifest| manifest.digest.clone());
            let restore = observe(&entry.previous, &mut manifests);
            let pin = entry.previous.manifest_pin()?;
            let restore_status = match restore {
                None => ManifestUnavailable,
                Some(manifest) if pin.as_deref().is_some_and(|pin| pin != manifest.digest) => {
                    PinMismatch
                }
                Some(manifest)
                    if entry
                        .previous
                        .validate_manifest_destination(&manifest.bundle)
                        .is_err() =>
                {
                    ScopeMismatch
                }
                Some(_) if pin.is_some() => MatchesPin,
                Some(_) => FollowsFile,
            };
            Ok(ToolRollbackProfile {
                profile: entry.profile.clone(),
                current: current.clone(),
                restore: entry.previous.clone(),
                current_manifest_sha256,
                restored_manifest_sha256: restore.map(|manifest| manifest.digest.clone()),
                restore_status,
            })
        })
        .collect()
}

fn review_token(receipt: &ReceiptPayload, profiles: &[ToolRollbackProfile]) -> Result<String> {
    let mut digest = Sha256::new_with_prefix(b"w11term-tool-rollout-rollback-v1\0");
    digest.update(serde_json::to_vec(&(
        &receipt.profiles_path,
        &receipt.candidate_manifest_sha256,
        profiles,
    ))?);
    Ok(digest_hex(digest))
}

pub fn rollback_tool_rollout(path: &Path, review: Option<&str>) -> Result<ToolRollbackReport> {
    let receipt = Receipt::load(path)?;
    let store = ProfileStore::new(receipt.profiles_path.clone())?;
    rollback(&store, receipt, review)
}

impl ProfileStore {
    /// Review or restore a tool rollout receipt for this catalog.
    pub fn rollback_tool_receipt(
        &self,
        path: &Path,
        review: Option<&str>,
    ) -> Result<ToolRollbackReport> {
        let receipt = Receipt::load(path)?;
        receipt::check_catalog(&receipt.profiles_path, self.path())?;
        rollback(self, receipt, review)
    }
}

impl ToolRolloutReport {
    pub(super) fn authenticate_rollback_receipt(&mut self) -> Result<()> {
        let payload = ReceiptPayload::from_report(self);
        self.receipt_authentication = Some(receipt::seal(receipt::Kind::Tool, &payload)?);
        Ok(())
    }

    /// Save a receipt that both the Windows audit and the CLI can open.
    pub fn save_rollback_receipt(&self, path: &Path) -> Result<()> {
        ensure!(
            self.applied,
            "Apply the SSH tool rollout before saving its receipt"
        );
        ensure!(
            self.changed_profiles > 0,
            "The rollout did not change any profiles"
        );
        receipt::verify(
            receipt::Kind::Tool,
            &ReceiptPayload::from_report(self),
            self.receipt_authentication.as_ref(),
        )?;
        receipt::write(path, self)
    }

    /// Review or restore this applied rollout without exporting a receipt.
    pub fn rollback(&self, review: Option<&str>) -> Result<ToolRollbackReport> {
        let receipt = ReceiptPayload::from_report(self).checked()?;
        let store = ProfileStore::new(receipt.profiles_path.clone())?;
        rollback(&store, receipt, review)
    }
}

fn rollback(
    store: &ProfileStore,
    receipt: ReceiptPayload,
    review: Option<&str>,
) -> Result<ToolRollbackReport> {
    const STALE: &str = "The rollback manifests or approvals changed. Preview the rollback again.";
    let rows = plan(&receipt, &store.load()?)?;
    let token = review_token(&receipt, &rows)?;
    if let Some(review) = review {
        let review = normalize_sha256(review)?;
        ensure!(token == review, STALE);
        store.modify(|entries, catalog| {
            let current = plan(&receipt, &catalog.profiles)?;
            ensure!(review_token(&receipt, &current)? == review, STALE);
            for entry in &current {
                write_binding(
                    entries,
                    &entry.profile,
                    &entry.restore.bundle,
                    entry.restore.manifest_sha256.as_deref(),
                )?;
            }
            Ok(CatalogEdit::default())
        })?;
    }
    Ok(ToolRollbackReport {
        profiles_path: store.path().to_owned(),
        changed_profiles: rows.len(),
        profiles: rows,
        applied: review.is_some(),
        review: token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::tools::{ToolManifestBaseline, ToolRolloutProfile};

    #[test]
    fn tool_rollout_receipt_authenticates_serialized_rollback_rows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let candidate_path = dir.path().join("candidate.json");
        let candidate_digest = "b".repeat(64);
        let baseline_digest = "a".repeat(64);
        let previous = ToolSync {
            bundle: dir.path().join("baseline.json"),
            manifest_sha256: Some(baseline_digest.clone()),
            name: "tools".into(),
            bin_directory: ".local/bin".into(),
            host: "build.example".into(),
            user: "operator".into(),
            port: 22,
            fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
            home: "/home/operator".into(),
            add_to_path: None,
        };
        let unchanged = ToolSync {
            bundle: candidate_path.clone(),
            manifest_sha256: Some(candidate_digest.clone()),
            ..previous.clone()
        };
        let mut report = ToolRolloutReport {
            profiles_path: dir.path().join("profiles.json"),
            candidate_path,
            candidate_manifest_sha256: candidate_digest.clone(),
            candidate_commands: vec!["rg".into()],
            candidate_builds: None,
            profiles: vec![
                ToolRolloutProfile {
                    profile: "Build".into(),
                    previous,
                    baseline: ToolManifestBaseline::Pinned(baseline_digest),
                    changes: None,
                    next_pin: Some(candidate_digest.clone()),
                    changed: true,
                },
                ToolRolloutProfile {
                    profile: "Already current".into(),
                    previous: unchanged,
                    baseline: ToolManifestBaseline::Pinned(candidate_digest.clone()),
                    changes: None,
                    next_pin: Some(candidate_digest),
                    changed: false,
                },
            ],
            changed_profiles: 1,
            applied: true,
            review: "review".into(),
            receipt_authentication: None,
        };
        report.authenticate_rollback_receipt()?;
        let encoded = serde_json::to_value(&report)?;
        let verified = serde_json::from_value::<Receipt>(encoded.clone())?.verify()?;
        assert_eq!(verified.profiles.len(), 1);
        assert_eq!(verified.profiles[0].profile, "Build");

        let mut changed = encoded.clone();
        changed["profiles"][0]["previous"]["name"] = "other-tools".into();
        assert!(
            serde_json::from_value::<Receipt>(changed)?
                .verify()
                .is_err()
        );

        let mut missing_row = encoded;
        missing_row["profiles"].as_array_mut().unwrap().pop();
        assert!(
            serde_json::from_value::<Receipt>(missing_row)?
                .verify()
                .is_err()
        );
        Ok(())
    }
}
