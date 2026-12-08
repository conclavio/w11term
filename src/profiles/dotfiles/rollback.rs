use super::*;
use crate::profiles::receipt;
use serde::Deserialize;

const APPLIED_REQUIRED: &str = "Choose the reply from an applied dotfile rollout";

#[derive(Serialize, Deserialize)]
struct Receipt {
    profiles_path: PathBuf,
    candidate_path: PathBuf,
    applied: bool,
    #[serde(default)]
    changed_profiles: usize,
    profiles: Vec<ReceiptProfile>,
}

#[derive(Serialize, Deserialize)]
struct ReceiptProfile {
    profile: String,
    previous: DotfileSync,
    candidate_bundle_sha256: String,
    next_pin: Option<String>,
    changed: bool,
}

#[derive(Deserialize)]
struct SealedReceipt {
    #[serde(flatten)]
    receipt: Receipt,
    receipt_authentication: Option<receipt::Seal>,
}

impl Receipt {
    fn load(path: &Path) -> Result<Self> {
        let saved: SealedReceipt = receipt::read(path, "dotfile")?;
        ensure!(saved.receipt.applied, APPLIED_REQUIRED);
        receipt::verify(
            receipt::Kind::Dotfile,
            &saved.receipt,
            saved.receipt_authentication.as_ref(),
        )?;
        saved.receipt.checked()
    }

    fn from_profiles(
        profiles_path: &Path,
        candidate_path: &Path,
        applied: bool,
        profiles: &[DotfileRolloutProfile],
    ) -> Self {
        Self {
            profiles_path: profiles_path.to_owned(),
            candidate_path: candidate_path.to_owned(),
            applied,
            changed_profiles: profiles.iter().filter(|entry| entry.changed).count(),
            profiles: profiles
                .iter()
                .map(|entry| ReceiptProfile {
                    profile: entry.profile.clone(),
                    previous: entry.previous.clone(),
                    candidate_bundle_sha256: entry.candidate_bundle_sha256.clone(),
                    next_pin: entry.next_pin.clone(),
                    changed: entry.changed,
                })
                .collect(),
        }
    }

    fn checked(mut self) -> Result<Self> {
        ensure!(self.applied, APPLIED_REQUIRED);
        ensure!(
            self.profiles_path.is_absolute() && self.candidate_path.is_absolute(),
            "The rollout receipt must identify the original catalog and bundle paths"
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
        self.profiles
            .sort_unstable_by(|a, b| a.profile.cmp(&b.profile));
        ensure!(
            self.profiles
                .windows(2)
                .all(|pair| pair[0].profile != pair[1].profile),
            "A profile appears more than once in the receipt"
        );
        for entry in &self.profiles {
            let previous = &entry.previous;
            let candidate = &entry.candidate_bundle_sha256;
            ensure!(
                normalize_sha256(candidate)? == *candidate,
                "Invalid candidate digest in the rollout receipt"
            );
            ensure!(
                entry.next_pin.as_deref()
                    == previous.bundle_sha256.as_ref().map(|_| candidate.as_str()),
                "The receipt changes the pin policy for {}",
                entry.profile
            );
            ensure!(
                previous.bundle.is_absolute() || previous.bundle.as_os_str().is_empty(),
                "Invalid previous bundle path for {}",
                entry.profile
            );
            ensure!(
                previous.bundle != self.candidate_path || previous.bundle_sha256 != entry.next_pin,
                "The receipt marks an unchanged profile as updated"
            );
        }
        Ok(self)
    }
}

pub(super) fn seal_rollout(rollout: &Rollout<'_>) -> Result<receipt::Seal> {
    let receipt =
        Receipt::from_profiles(rollout.catalog, rollout.candidate, true, &rollout.profiles);
    receipt::seal(receipt::Kind::Dotfile, &receipt)
}

#[derive(Serialize)]
pub struct DotfileRollbackProfile {
    pub profile: String,
    pub current: DotfileSync,
    pub restore: DotfileSync,
    pub current_bundle_sha256: Option<String>,
    pub restored_bundle_sha256: Option<String>,
    pub restore_status: DotfileRestoreStatus,
    #[serde(skip)]
    pub restored_fragments: Option<Arc<[String; 2]>>,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DotfileRestoreStatus {
    BundleUnavailable,
    FollowsFile,
    MatchesPin,
    PinMismatch,
}

#[derive(Serialize)]
pub struct DotfileRollbackReport {
    pub profiles_path: PathBuf,
    pub profiles: Vec<DotfileRollbackProfile>,
    pub changed_profiles: usize,
    pub applied: bool,
    pub review: String,
}

fn observed_contents<'a>(
    settings: &DotfileSync,
    files: &'a mut BTreeMap<PathBuf, Vec<ShellContents>>,
) -> Option<&'a ShellContents> {
    files
        .entry(settings.bundle.clone())
        .or_insert_with(|| {
            DotfileBundle::load(&settings.bundle)
                .and_then(|bundle| ShellContents::capture(&bundle))
                .unwrap_or_default()
        })
        .iter()
        .find(|contents| contents.shell == settings.shell)
}

fn plan(
    receipt: &Receipt,
    profiles: &BTreeMap<String, SshOptions>,
) -> Result<Vec<DotfileRollbackProfile>> {
    let mut files = BTreeMap::new();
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
            expected.bundle = receipt.candidate_path.clone();
            expected.bundle_sha256 = entry.next_pin.clone();
            ensure!(
                current == &expected,
                "The dotfiles approval for {} no longer matches the applied rollout",
                entry.profile
            );
            let current_bundle_sha256 =
                observed_contents(current, &mut files).map(|contents| contents.digest.clone());
            let restored = observed_contents(&entry.previous, &mut files);
            let restored_bundle_sha256 = restored.map(|contents| contents.digest.clone());
            let restore_status = match (
                restored_bundle_sha256.as_deref(),
                entry.previous.bundle_sha256.as_deref(),
            ) {
                (None, _) => DotfileRestoreStatus::BundleUnavailable,
                (Some(_), None) => DotfileRestoreStatus::FollowsFile,
                (Some(digest), Some(pin)) if digest == pin => DotfileRestoreStatus::MatchesPin,
                (Some(_), Some(_)) => DotfileRestoreStatus::PinMismatch,
            };
            let restored_fragments = match restore_status {
                DotfileRestoreStatus::FollowsFile | DotfileRestoreStatus::MatchesPin => {
                    restored.map(|contents| Arc::clone(&contents.fragments))
                }
                DotfileRestoreStatus::BundleUnavailable | DotfileRestoreStatus::PinMismatch => None,
            };
            Ok(DotfileRollbackProfile {
                profile: entry.profile.clone(),
                current: current.clone(),
                restore: entry.previous.clone(),
                current_bundle_sha256,
                restored_bundle_sha256,
                restore_status,
                restored_fragments,
            })
        })
        .collect()
}

fn review_token(catalog: &Path, profiles: &[DotfileRollbackProfile]) -> Result<String> {
    let mut digest = Sha256::new_with_prefix(b"w11term-dotfiles-rollout-rollback-v1\0");
    digest.update(serde_json::to_vec(&(catalog, profiles))?);
    Ok(digest_hex(digest))
}

pub fn rollback_dotfile_rollout(
    receipt: &Path,
    review: Option<&str>,
) -> Result<DotfileRollbackReport> {
    let receipt = Receipt::load(receipt)?;
    let store = ProfileStore::new(receipt.profiles_path.clone())?;
    rollback(&store, receipt, review)
}

impl ProfileStore {
    /// Review or restore a receipt for this catalog.
    pub fn rollback_dotfile_receipt(
        &self,
        path: &Path,
        review: Option<&str>,
    ) -> Result<DotfileRollbackReport> {
        let receipt = Receipt::load(path)?;
        receipt::check_catalog(&receipt.profiles_path, self.path())?;
        rollback(self, receipt, review)
    }
}

impl DotfileRolloutReport {
    /// Save the same successful reply that the CLI accepts for a reviewed rollback.
    pub fn save_rollback_receipt(&self, path: &Path) -> Result<()> {
        ensure!(
            self.applied,
            "Apply the dotfile rollout before saving its receipt"
        );
        ensure!(
            self.changed_profiles > 0,
            "The rollout did not change any profiles"
        );
        receipt::write(path, self)
    }

    pub fn rollback(&self, review: Option<&str>) -> Result<DotfileRollbackReport> {
        let receipt = Receipt::from_profiles(
            &self.profiles_path,
            &self.candidate_path,
            self.applied,
            &self.profiles,
        )
        .checked()?;
        let store = ProfileStore::new(receipt.profiles_path.clone())?;
        rollback(&store, receipt, review)
    }
}

fn rollback(
    store: &ProfileStore,
    receipt: Receipt,
    review: Option<&str>,
) -> Result<DotfileRollbackReport> {
    const STALE: &str = "The rollback files or approvals changed. Preview the rollback again.";
    let rows = plan(&receipt, &store.load()?)?;
    let token = review_token(store.path(), &rows)?;
    if let Some(review) = review {
        let review = normalize_sha256(review)?;
        ensure!(token == review, STALE);
        store.modify(|values, catalog| {
            let current = plan(&receipt, &catalog.profiles)?;
            ensure!(review_token(store.path(), &current)? == review, STALE);
            for entry in &current {
                write_binding(
                    values,
                    &entry.profile,
                    &entry.restore.bundle,
                    entry.restore.bundle_sha256.as_deref(),
                )?;
            }
            Ok(CatalogEdit::default())
        })?;
    }
    Ok(DotfileRollbackReport {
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
    use serde_json::json;
    use std::fs;

    #[test]
    fn sealed_dotfile_receipt_survives_reformatting_and_rejects_changed_approval() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let catalog = root.join("profiles.json");
        let previous = root.join("original.json");
        let candidate = root.join("revision.json");
        let receipt_file = root.join("rollout-reply.json");
        let fingerprint = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        fs::write(&previous, br##"{"version":1,"bash":"# original"}"##)?;
        fs::write(&candidate, br##"{"version":1,"bash":"# revision"}"##)?;
        fs::write(
            &catalog,
            json!({"profiles": {"Fleet": {
                "host": "fleet.example.test", "user": "ops", "port": 22,
                "auth": "identity", "identity": "identity.key", "host_key": fingerprint,
                "dotfiles": {
                    "bundle": &previous, "shell": "bash", "home": "/home/ops",
                    "host": "fleet.example.test", "user": "ops", "port": 22,
                    "fingerprint": fingerprint,
                },
            }}})
            .to_string(),
        )?;
        let store = ProfileStore::new(catalog.clone())?;
        let profiles = ["Fleet".to_owned()];
        let preview = store.rollout_dotfiles(&profiles, &candidate, None)?;
        assert!(preview.receipt_authentication.is_none());
        let applied = store.rollout_dotfiles(&profiles, &candidate, Some(&preview.review))?;
        assert!(applied.receipt_authentication.is_some());
        applied.save_rollback_receipt(&receipt_file)?;
        let reply: Value = serde_json::from_slice(&fs::read(&receipt_file)?)?;

        fs::write(&receipt_file, serde_json::to_vec_pretty(&reply)?)?;
        let restored = store.rollback_dotfile_receipt(&receipt_file, None)?;
        assert_eq!(restored.profiles[0].restore.bundle, previous);
        let original = &restored.profiles[0];
        assert!(matches!(
            original.restore_status,
            DotfileRestoreStatus::FollowsFile
        ));
        assert_eq!(
            original.restored_fragments.as_deref(),
            Some(&[String::new(), "# original\n".into()]),
        );
        assert!(
            serde_json::to_value(original)?
                .get("restored_fragments")
                .is_none()
        );
        let rolled_out = fs::read(&catalog)?;
        for (field, value) in [
            (
                "/result/profiles/0/previous/bundle",
                json!(root.join("backup.json")),
            ),
            ("/result/profiles/0/profile", json!("Backup")),
        ] {
            let mut changed = reply.clone();
            *changed.pointer_mut(field).unwrap() = value;
            let parsed: SealedReceipt = serde_json::from_value(changed["result"].clone())?;
            assert!(parsed.receipt.checked().is_ok());
            fs::write(&receipt_file, serde_json::to_vec(&changed)?)?;
            assert!(Receipt::load(&receipt_file).is_err());
            assert_eq!(fs::read(&catalog)?, rolled_out);
        }

        let same_run = applied.rollback(None)?;
        assert_eq!(same_run.review, restored.review);
        fs::remove_file(&previous)?;
        let unavailable = applied.rollback(None)?;
        assert!(matches!(
            unavailable.profiles[0].restore_status,
            DotfileRestoreStatus::BundleUnavailable
        ));
        assert!(unavailable.profiles[0].restored_fragments.is_none());
        assert_ne!(unavailable.review, restored.review);
        Ok(())
    }
}
