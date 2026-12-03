use super::{
    DEFAULT_TIMEOUT,
    text_preview::{PreviewLimit, read_local_bytes},
    valid_folder_comparison_root,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const FORMAT: &str = "w11term-sftp-deployment-settings";
const VERSION: u8 = 1;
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
        ensure!(
            file.schema_version == VERSION,
            "Unsupported deployment check settings version {}",
            file.schema_version
        );
        let mut settings = file.options;
        settings.reference_file = resolve(&settings.reference_file, parent, "baseline")?;
        settings.policy_file = resolve(&settings.policy_file, parent, "policy")?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = settings_parent(path)?;
        self.validate()?;
        let relative_when_possible = |file: &Path| {
            file.strip_prefix(parent)
                .ok()
                .filter(|relative| !relative.as_os_str().is_empty())
                .unwrap_or(file)
                .to_owned()
        };
        let options = Self {
            reference_file: relative_when_possible(&self.reference_file),
            policy_file: relative_when_possible(&self.policy_file),
            ..self.clone()
        };
        let mut text = serde_json::to_string_pretty(&SettingsFile {
            format: FORMAT.into(),
            schema_version: VERSION,
            options,
        })?;
        text.push('\n');
        LIMIT.check_size(Some(text.len() as u64))?;
        crate::transcript::save(path, &text, false).context("Saving new deployment check settings")
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.reference_file.is_absolute() && self.policy_file.is_absolute(),
            "Choose absolute settings paths for the baseline and policy"
        );
        for path in [&self.reference_file, &self.policy_file] {
            ensure!(
                !path.as_os_str().as_encoded_bytes().contains(&0),
                "The baseline or policy path contains a NUL character"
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
            timeout_seconds: 25,
        };
        settings.save(&path).unwrap();
        assert!(settings.save(&path).is_err());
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
    fn rejects_invalid_inputs_and_saved_target_selectors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut document = json!({
            "format": FORMAT,
            "schema_version": VERSION,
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
        document["schema_version"] = json!(2);
        assert!(load(&document).is_err());
        fs::write(&path, vec![b' '; LIMIT.bytes as usize + 1]).unwrap();
        assert!(DeploymentCheckSettings::load(&path).is_err());
    }
}
