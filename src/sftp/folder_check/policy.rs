use crate::sftp::{
    FolderComparisonScope,
    deployment_settings::{DeploymentInput, open_referenced},
    folder_comparison::scope::includes_path,
    valid_comparison_file_path,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const FORMAT: &str = "w11term-sftp-folder-check-policy";
const VERSION: u32 = 1;
pub(in crate::sftp) const MAX_POLICY_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentPolicy {
    name: String,
    pub criteria: Criteria,
}

impl DeploymentPolicy {
    pub fn new(file: &Path, criteria: Criteria) -> Self {
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy())
            .filter(|name| valid_policy_name(name))
            .map(|name| name.into_owned())
            .unwrap_or_else(|| "Recorded policy".into());
        Self { name, criteria }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(in crate::sftp) fn validate(&self) -> Result<()> {
        ensure!(
            valid_policy_name(&self.name),
            "Invalid recorded policy name"
        );
        encode_policy(&self.criteria).context("Invalid recorded folder policy")?;
        Ok(())
    }
}

fn valid_policy_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 4096
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourcePolicy {
    pub root: Option<String>,
    pub destination: Option<String>,
}

impl SourcePolicy {
    fn is_empty(&self) -> bool {
        self.root.is_none() && self.destination.is_none()
    }
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Criteria {
    pub max_changed_paths: usize,
    pub path_prefixes: BTreeSet<String>,
    pub exclude_path_prefixes: BTreeSet<String>,
    pub require_matching_sha256: BTreeSet<String>,
    #[serde(skip_serializing_if = "SourcePolicy::is_empty")]
    pub reference: SourcePolicy,
    #[serde(skip_serializing_if = "SourcePolicy::is_empty")]
    pub current: SourcePolicy,
}

impl Criteria {
    pub fn validate(&self) -> Result<()> {
        for path in self
            .path_prefixes
            .iter()
            .chain(&self.exclude_path_prefixes)
            .chain(&self.require_matching_sha256)
        {
            ensure!(
                valid_comparison_file_path(path),
                "{path:?} must be a relative SFTP path"
            );
        }
        for path in &self.require_matching_sha256 {
            ensure!(
                self.includes(path),
                "Required SHA-256 path {path:?} falls outside the selected scope"
            );
        }
        for source in [&self.reference, &self.current] {
            for label in source.root.iter().chain(&source.destination) {
                ensure!(
                    !label.is_empty() && !label.contains('\0'),
                    "A source expectation needs a nonempty root or destination"
                );
            }
        }
        Ok(())
    }

    pub fn includes(&self, path: &str) -> bool {
        includes_path(&self.path_prefixes, &self.exclude_path_prefixes, path)
    }

    pub(crate) fn inventory_scope(&self) -> FolderComparisonScope {
        FolderComparisonScope {
            path_prefixes: self.path_prefixes.clone(),
            exclude_path_prefixes: self.exclude_path_prefixes.clone(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy<T = Criteria> {
    format: String,
    schema_version: u32,
    criteria: T,
}

pub fn open_policy(path: &Path) -> Result<Criteria> {
    ensure!(
        path.is_absolute(),
        "Choose an absolute folder check policy path"
    );
    let context = || format!("Reading folder check policy {}", path.display());
    let file = File::open(path).with_context(context)?;
    ensure!(file.metadata()?.is_file(), "Choose a regular policy file");
    read_policy(file).with_context(context)
}

pub fn open_policy_input(input: &DeploymentInput<PathBuf>) -> Result<Criteria> {
    match input {
        DeploymentInput::Selected(path) => open_policy(path),
        DeploymentInput::Referenced(path) => read_policy(open_referenced(path)?)
            .with_context(|| format!("Reading folder check policy {}", path.display())),
    }
}

fn read_policy(file: File) -> Result<Criteria> {
    let mut bytes = Vec::new();
    file.take(MAX_POLICY_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_POLICY_BYTES,
        "Folder check policy exceeds 1 MiB"
    );
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let policy: Policy =
        serde_json::from_slice(bytes).context("Invalid folder check policy JSON")?;
    ensure!(
        policy.format == FORMAT,
        "Unrecognized folder check policy format"
    );
    ensure!(
        policy.schema_version == VERSION,
        "Unsupported folder check policy version {}",
        policy.schema_version
    );
    policy.criteria.validate()?;
    Ok(policy.criteria)
}

pub fn write_policy(criteria: Criteria, output: &mut dyn Write) -> io::Result<()> {
    output.write_all(&encode_policy(&criteria)?)
}

fn encode_policy(criteria: &Criteria) -> io::Result<Vec<u8>> {
    criteria.validate().map_err(io::Error::other)?;
    let policy = Policy {
        format: FORMAT.into(),
        schema_version: VERSION,
        criteria,
    };
    let mut bytes = serde_json::to_vec_pretty(&policy)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_POLICY_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Folder check policy exceeds 1 MiB",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_writer_rejects_unreadable_policies_before_writing() {
        let mut output = Vec::new();
        let invalid = Criteria {
            path_prefixes: BTreeSet::from(["../outside".into()]),
            ..Default::default()
        };
        assert!(write_policy(invalid, &mut output).is_err());
        let too_large = Criteria {
            current: SourcePolicy {
                destination: Some("x".repeat(MAX_POLICY_BYTES as usize)),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(write_policy(too_large, &mut output).is_err());
        assert!(output.is_empty());
    }
}
