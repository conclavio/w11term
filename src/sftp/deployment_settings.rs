use super::{
    DEFAULT_TIMEOUT, TransferCancel,
    deployment_evidence::EarlierEvidence,
    normalize_sha256,
    text_preview::{PreviewLimit, read_local_bytes},
    valid_folder_comparison_root,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub mod bundle;
mod verify;
pub use verify::{DeploymentSettingsSourceIssue, DeploymentSettingsVerification};

const FORMAT: &str = "w11term-sftp-deployment-settings";
const VERSION_BASE: u8 = 1;
const VERSION_UNPINNED_EVIDENCE: u8 = 2;
const VERSION_PINNED_EVIDENCE: u8 = 3;
const LIMIT: PreviewLimit = PreviewLimit {
    bytes: 512 * 1024,
    name: "Deployment check settings",
    limit: "the 512 KiB settings limit",
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentCheckSettings {
    pub reference_file: PathBuf,
    pub policy_file: PathBuf,
    pub current_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier_evidence: Option<EarlierEvidence>,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
}

/// Local input provenance for a single deployment check. Only its value is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeploymentInput<T> {
    Selected(T),
    Referenced(T),
}

impl<T> DeploymentInput<T> {
    fn new(value: T, referenced: bool) -> Self {
        if referenced {
            Self::Referenced(value)
        } else {
            Self::Selected(value)
        }
    }

    pub fn value(&self) -> &T {
        match self {
            Self::Selected(value) | Self::Referenced(value) => value,
        }
    }

    pub fn into_inner(self) -> T {
        match self {
            Self::Selected(value) | Self::Referenced(value) => value,
        }
    }

    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> DeploymentInput<U> {
        match self {
            Self::Selected(value) => DeploymentInput::Selected(map(value)),
            Self::Referenced(value) => DeploymentInput::Referenced(map(value)),
        }
    }

    pub fn is_referenced(&self) -> bool {
        matches!(self, Self::Referenced(_))
    }

    pub(super) fn as_ref(&self) -> DeploymentInput<&T> {
        DeploymentInput::new(self.value(), self.is_referenced())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentCheckInputs {
    pub reference_file: DeploymentInput<PathBuf>,
    pub policy_file: DeploymentInput<PathBuf>,
    pub current_root: String,
    pub earlier_evidence: Option<DeploymentInput<EarlierEvidence>>,
    pub timeout_seconds: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    format: String,
    schema_version: u8,
    options: DeploymentCheckSettings,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT
}

pub fn valid_deployment_timeout(seconds: u64) -> bool {
    (1..=3600).contains(&seconds)
}

impl DeploymentCheckSettings {
    pub fn load(path: &Path) -> Result<Self> {
        let parent = settings_parent(path)?;
        let bytes = read_local_bytes(path, &LIMIT)
            .with_context(|| format!("Opening deployment settings {}", path.display()))?;
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let file: SettingsFile =
            serde_json::from_slice(bytes).context("Invalid deployment check settings JSON")?;
        ensure!(
            file.format == FORMAT,
            "Unrecognized deployment check settings format"
        );
        let mut settings = file.options;
        match file.schema_version {
            VERSION_BASE => ensure!(
                settings.earlier_evidence.is_none(),
                "Earlier evidence requires a newer deployment settings version"
            ),
            VERSION_UNPINNED_EVIDENCE => ensure!(
                matches!(
                    settings.earlier_evidence,
                    Some(EarlierEvidence::Unpinned(_))
                ),
                "Deployment settings version 2 require an earlier evidence path"
            ),
            VERSION_PINNED_EVIDENCE => {
                let Some(EarlierEvidence::Pinned { sha256, .. }) = &mut settings.earlier_evidence
                else {
                    bail!(
                        "Deployment settings version 3 require an earlier evidence path and SHA-256"
                    );
                };
                *sha256 = normalize_sha256(sha256).context("Invalid earlier evidence SHA-256")?;
            }
            version => bail!("Unsupported deployment check settings version {version}"),
        }
        settings.reference_file = resolve(&settings.reference_file, parent, "baseline")?;
        settings.policy_file = resolve(&settings.policy_file, parent, "policy")?;
        if let Some(earlier) = &mut settings.earlier_evidence {
            *earlier.path_mut() = resolve(earlier.path(), parent, "earlier evidence")?;
        }
        settings.validate()?;
        Ok(settings)
    }

    /// Save the settings and return the verified earlier archive reference, if selected.
    pub fn save(&self, path: &Path) -> Result<Option<EarlierEvidence>> {
        Ok(self
            .clone()
            .into_inputs(false)
            .save(path)?
            .map(DeploymentInput::into_inner))
    }

    /// Import a saved recipe as referenced input, or provide explicitly selected paths.
    pub fn into_inputs(self, referenced: bool) -> DeploymentCheckInputs {
        DeploymentCheckInputs {
            reference_file: DeploymentInput::new(self.reference_file, referenced),
            policy_file: DeploymentInput::new(self.policy_file, referenced),
            current_root: self.current_root,
            earlier_evidence: self
                .earlier_evidence
                .map(|evidence| DeploymentInput::new(evidence, referenced)),
            timeout_seconds: self.timeout_seconds,
        }
    }

    fn write_file(
        &self,
        path: &Path,
        parent: &Path,
        earlier_evidence: Option<EarlierEvidence>,
    ) -> Result<()> {
        let relative_when_possible = |file: &Path| {
            file.strip_prefix(parent)
                .ok()
                .filter(|relative| !relative.as_os_str().is_empty())
                .unwrap_or(file)
                .to_owned()
        };
        let mut options = Self {
            reference_file: relative_when_possible(&self.reference_file),
            policy_file: relative_when_possible(&self.policy_file),
            earlier_evidence,
            ..self.clone()
        };
        if let Some(earlier) = &mut options.earlier_evidence {
            *earlier.path_mut() = relative_when_possible(earlier.path());
        }
        let mut text = serde_json::to_string_pretty(&SettingsFile {
            format: FORMAT.into(),
            schema_version: if options.earlier_evidence.is_some() {
                VERSION_PINNED_EVIDENCE
            } else {
                VERSION_BASE
            },
            options,
        })?;
        text.push('\n');
        LIMIT.check_size(Some(text.len() as u64))?;
        crate::transcript::save(path, &text, false).context("Saving new deployment check settings")
    }

    fn validate(&self) -> Result<()> {
        validate_inputs(
            &self.reference_file,
            &self.policy_file,
            self.earlier_evidence.as_ref(),
            &self.current_root,
            self.timeout_seconds,
        )
    }
}

impl DeploymentCheckInputs {
    pub fn into_settings(self) -> DeploymentCheckSettings {
        DeploymentCheckSettings {
            reference_file: self.reference_file.into_inner(),
            policy_file: self.policy_file.into_inner(),
            current_root: self.current_root,
            earlier_evidence: self.earlier_evidence.map(DeploymentInput::into_inner),
            timeout_seconds: self.timeout_seconds,
        }
    }

    /// Save the recipe and return the earlier evidence with its new pin and original provenance.
    pub fn save(&self, path: &Path) -> Result<Option<DeploymentInput<EarlierEvidence>>> {
        let parent = settings_parent(path)?;
        self.validate()?;
        let earlier = self
            .earlier_evidence
            .as_ref()
            .map(|earlier| EarlierEvidence::pin_input(earlier, &TransferCancel::default()))
            .transpose()?;
        self.clone().into_settings().write_file(
            path,
            parent,
            earlier.as_ref().map(|input| input.value().clone()),
        )?;
        Ok(earlier)
    }

    fn validate(&self) -> Result<()> {
        validate_inputs(
            self.reference_file.value(),
            self.policy_file.value(),
            self.earlier_evidence.as_ref().map(DeploymentInput::value),
            &self.current_root,
            self.timeout_seconds,
        )
    }
}

fn validate_inputs(
    reference_file: &Path,
    policy_file: &Path,
    earlier_evidence: Option<&EarlierEvidence>,
    current_root: &str,
    timeout_seconds: u64,
) -> Result<()> {
    for (name, path) in [("baseline", reference_file), ("policy", policy_file)]
        .into_iter()
        .chain(earlier_evidence.map(|evidence| ("earlier evidence", evidence.path())))
    {
        ensure!(path.is_absolute(), "Choose an absolute {name} path");
        ensure!(
            !path.as_os_str().as_encoded_bytes().contains(&0),
            "The {name} path contains a NUL character"
        );
    }
    ensure!(
        valid_folder_comparison_root(current_root),
        "Use a canonical absolute SFTP deployment folder"
    );
    ensure!(
        valid_deployment_timeout(timeout_seconds),
        "SFTP timeout must be 1..=3600 seconds"
    );
    Ok(())
}

pub(super) fn open_referenced(path: &Path) -> Result<File> {
    crate::local_files::open_read_only(path, FILE_SHARE_READ)
        .with_context(|| format!("Opening referenced deployment input {}", path.display()))?
        .with_context(|| {
            format!(
                "Referenced deployment input is unavailable: {}",
                path.display()
            )
        })
}

fn settings_parent(path: &Path) -> Result<&Path> {
    ensure!(
        path.is_absolute(),
        "Choose an absolute deployment settings file path"
    );
    path.parent().context("Choose a deployment settings file")
}

fn resolve(path: &Path, parent: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        !path.as_os_str().is_empty(),
        "The {name} path in deployment settings is empty"
    );
    let full = if path.is_absolute() {
        path.to_owned()
    } else {
        ensure!(
            !path.has_root() && !matches!(path.components().next(), Some(Component::Prefix(_))),
            "The {name} path must be absolute or relative to the deployment settings file"
        );
        parent.join(path)
    };
    if matches!(
        full.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))
    ) {
        // Match DOS path resolution for ordinary relative settings paths before the local opener.
        std::path::absolute(&full).with_context(|| format!("Resolving deployment {name} path"))
    } else {
        Ok(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::deployment_evidence::{Export, compare::EarlierRun};
    use serde_json::{Value, json};
    use std::fs;

    #[test]
    fn copies_resolve_colocated_inputs_at_the_new_location() {
        let original = tempfile::tempdir().unwrap();
        let moved = tempfile::tempdir().unwrap();
        let path = original.path().join("settings.json");
        let settings = DeploymentCheckSettings {
            reference_file: original.path().join("known good.w11folder"),
            policy_file: moved.path().join("external-policy.json"),
            current_root: "/opt/current".into(),
            earlier_evidence: None,
            timeout_seconds: 25,
        };
        settings.save(&path).unwrap();
        assert!(settings.save(&path).is_err());
        let plain: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(plain["schema_version"], VERSION_BASE);
        assert!(plain["options"].get("earlier_evidence").is_none());
        assert_eq!(DeploymentCheckSettings::load(&path).unwrap(), settings);
        let copied = moved.path().join("settings.json");
        fs::copy(&path, &copied).unwrap();
        let loaded = DeploymentCheckSettings::load(&copied).unwrap();
        assert_eq!(
            loaded.reference_file,
            moved.path().join("known good.w11folder")
        );
        assert_eq!(loaded.policy_file, settings.policy_file);
        assert_eq!(loaded.timeout_seconds, 25);
    }

    #[test]
    fn parent_relative_settings_stage_both_local_inputs_under_their_original_names() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        for folder in ["baseline", "policy", "settings"] {
            fs::create_dir(root.join(folder))?;
        }
        let reference = root.join("baseline/inputs.json");
        let policy = root.join("policy/inputs.json");
        fs::write(&reference, "baseline bytes")?;
        fs::write(&policy, "policy bytes")?;
        let file = root.join("settings/deployment.json");
        fs::write(
            &file,
            serde_json::to_vec(&json!({
                "format": FORMAT,
                "schema_version": VERSION_BASE,
                "options": {
                    "reference_file": "../baseline/inputs.json",
                    "policy_file": "../policy/inputs.json",
                    "current_root": "/current",
                },
            }))?,
        )?;

        let inputs = DeploymentCheckSettings::load(&file)?.into_inputs(true);
        assert_eq!(
            inputs.reference_file,
            DeploymentInput::Referenced(reference.clone())
        );
        assert_eq!(
            inputs.policy_file,
            DeploymentInput::Referenced(policy.clone())
        );
        let prepared = bundle::prepare_inputs(&inputs, &TransferCancel::default())?;
        assert_eq!(prepared.original_reference(), Some(reference.as_path()));
        assert_eq!(prepared.original_policy(), Some(policy.as_path()));
        let staged = prepared.options();
        assert_ne!(staged.reference_file, staged.policy_file);
        assert_eq!(staged.reference_file.file_name(), reference.file_name());
        assert_eq!(staged.policy_file.file_name(), policy.file_name());
        assert_eq!(fs::read(&staged.reference_file)?, b"baseline bytes");
        assert_eq!(fs::read(&staged.policy_file)?, b"policy bytes");
        let staged_reference = staged.reference_file.clone();
        drop(prepared);
        assert!(!staged_reference.exists());
        Ok(())
    }

    #[test]
    fn earlier_evidence_resolves_relative_to_relocated_settings() {
        let original = tempfile::tempdir().unwrap();
        let moved = tempfile::tempdir().unwrap();
        let path = original.path().join("rollout.json");
        let relative = Path::new("evidence").join("before.zip");
        let before = original.path().join(&relative);
        fs::create_dir(before.parent().unwrap()).unwrap();
        let write_run = |path, policy| {
            Export::new(path)
                .unwrap()
                .publish(
                    &json!({
                        "format": "w11term-sftp-deployment-batch",
                        "schema_version": 1,
                        "status": "inconclusive",
                        "reference": {"path": "/baseline", "saved_unix_seconds": 1},
                        "policy": policy,
                        "targets": [{"pane":1,"path":"/current","error":"Unavailable"}],
                    }),
                    &TransferCancel::default(),
                )
                .unwrap();
        };
        write_run(before.clone(), "policy.json");
        let settings = DeploymentCheckSettings {
            reference_file: original.path().join("baseline.w11folder"),
            policy_file: original.path().join("policy.json"),
            current_root: "/current".into(),
            timeout_seconds: 12,
            earlier_evidence: Some(EarlierEvidence::Unpinned(before.clone())),
        };
        let earlier = settings.save(&path).unwrap().unwrap();
        assert_eq!(
            DeploymentCheckSettings::load(&path)
                .unwrap()
                .earlier_evidence,
            Some(earlier)
        );
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["schema_version"], VERSION_PINNED_EVIDENCE);
        let sha256 =
            crate::sftp::checksum::local_sha256(&before, &TransferCancel::default()).unwrap();
        assert_eq!(
            saved["options"]["earlier_evidence"],
            json!({"path": relative, "sha256": sha256})
        );
        let copied = moved.path().join("rollout.json");
        fs::copy(&path, &copied).unwrap();
        let moved_archive = moved.path().join(&relative);
        fs::create_dir(moved_archive.parent().unwrap()).unwrap();
        fs::copy(&before, &moved_archive).unwrap();
        let relocated = DeploymentCheckSettings::load(&copied).unwrap();
        assert_eq!(
            relocated.earlier_evidence.as_ref(),
            Some(&EarlierEvidence::Pinned {
                path: moved_archive.clone(),
                sha256
            })
        );
        let cancel = TransferCancel::default();
        let relocated = relocated.into_inputs(true);
        let earlier = relocated.earlier_evidence.as_ref().unwrap();
        assert!(EarlierRun::open_input(earlier, &cancel).is_ok());
        let repinned = relocated.save(&moved.path().join("reviewed.json")).unwrap();
        assert_eq!(repinned.as_ref(), Some(earlier));
        let replacement = moved.path().join("replacement.zip");
        write_run(replacement.clone(), "other policy.json");
        fs::copy(replacement, &moved_archive).unwrap();
        let error = EarlierRun::open_input(earlier, &cancel).err().unwrap();
        assert!(format!("{error:#}").contains("SHA-256 differs"));
        let rejected = moved.path().join("changed.json");
        assert!(relocated.save(&rejected).is_err());
        assert!(!rejected.exists());
    }

    #[test]
    fn rejects_invalid_inputs_and_saved_target_selectors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut document = json!({
            "format": FORMAT,
            "schema_version": VERSION_BASE,
            "options": {
                "reference_file": "good.w11folder",
                "policy_file": "policy.json",
                "current_root": "/",
            }
        });
        let load = |value: &Value| {
            fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
            DeploymentCheckSettings::load(&path)
        };
        assert_eq!(load(&document).unwrap().timeout_seconds, DEFAULT_TIMEOUT);
        for (field, value) in [
            ("reference_file", json!("")),
            ("policy_file", json!("C:drive-relative.json")),
            ("current_root", json!("/a/../b")),
            ("timeout_seconds", json!(3601)),
            ("window_id", json!(1)),
            ("report_directory", json!("evidence")),
        ] {
            let mut bad = document.clone();
            bad["options"][field] = value;
            assert!(load(&bad).is_err(), "{field}");
        }
        let mut legacy_with_evidence = document.clone();
        legacy_with_evidence["options"]["earlier_evidence"] = json!("before.zip");
        assert!(load(&legacy_with_evidence).is_err());
        document["schema_version"] = json!(VERSION_UNPINNED_EVIDENCE);
        assert!(load(&document).is_err());
        for invalid in ["", "C:drive-relative.zip", "before\0.zip"] {
            let mut bad = document.clone();
            bad["options"]["earlier_evidence"] = json!(invalid);
            assert!(load(&bad).is_err(), "{invalid:?}");
        }
        let mut legacy = document.clone();
        legacy["options"]["earlier_evidence"] = json!("before.zip");
        assert_eq!(
            load(&legacy).unwrap().earlier_evidence,
            Some(EarlierEvidence::Unpinned(
                directory.path().join("before.zip")
            ))
        );
        legacy["schema_version"] = json!(VERSION_PINNED_EVIDENCE);
        assert!(load(&legacy).is_err());
        legacy["options"]["earlier_evidence"] = json!({"path":"before.zip", "sha256":"invalid"});
        assert!(load(&legacy).is_err());
        legacy["options"]["earlier_evidence"] =
            json!({"path":"before.zip", "sha256":"0".repeat(64), "extra":1});
        assert!(load(&legacy).is_err());
        fs::write(&path, vec![b' '; LIMIT.bytes as usize + 1]).unwrap();
        assert!(DeploymentCheckSettings::load(&path).is_err());
    }
}
