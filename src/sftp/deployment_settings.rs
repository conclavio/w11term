use super::{
    DEFAULT_TIMEOUT, TransferCancel,
    deployment_evidence::EarlierEvidence,
    normalize_sha256,
    text_preview::{PreviewLimit, read_local_bytes},
    valid_folder_comparison_root,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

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
        let parent = settings_parent(path)?;
        self.validate()?;
        let earlier_evidence = self
            .earlier_evidence
            .as_ref()
            .map(|earlier| earlier.pin(&TransferCancel::default()))
            .transpose()?;
        self.write_file(path, parent, earlier_evidence.clone())?;
        Ok(earlier_evidence)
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
        for (name, path) in [
            ("baseline", self.reference_file.as_path()),
            ("policy", self.policy_file.as_path()),
        ]
        .into_iter()
        .chain(
            self.earlier_evidence
                .as_ref()
                .map(|evidence| ("earlier evidence", evidence.path())),
        ) {
            ensure!(path.is_absolute(), "Choose an absolute {name} path");
            ensure!(
                !path.as_os_str().as_encoded_bytes().contains(&0),
                "The {name} path contains a NUL character"
            );
        }
        ensure!(
            valid_folder_comparison_root(&self.current_root),
            "Use a canonical absolute SFTP deployment folder"
        );
        ensure!(
            valid_deployment_timeout(self.timeout_seconds),
            "SFTP timeout must be 1..=3600 seconds"
        );
        Ok(())
    }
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
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    ensure!(
        !path.has_root() && !matches!(path.components().next(), Some(Component::Prefix(_))),
        "The {name} path must be absolute or relative to the deployment settings file"
    );
    Ok(parent.join(path))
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
        assert!(EarlierRun::open(relocated.earlier_evidence.as_ref().unwrap(), &cancel).is_ok());
        let replacement = moved.path().join("replacement.zip");
        write_run(replacement.clone(), "other policy.json");
        fs::copy(replacement, &moved_archive).unwrap();
        let error = EarlierRun::open(relocated.earlier_evidence.as_ref().unwrap(), &cancel)
            .err()
            .unwrap();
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
