use crate::sftp::valid_comparison_file_path;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    iter,
    path::Path,
};

const FORMAT: &str = "w11term-sftp-folder-check-policy";
const VERSION: u32 = 1;
const MAX_POLICY_BYTES: u64 = 1024 * 1024;

#[derive(Default, Deserialize, Serialize)]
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

#[derive(Default, Deserialize, Serialize)]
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
        (self.path_prefixes.is_empty()
            || path_prefixes(path).any(|prefix| self.path_prefixes.contains(prefix)))
            && !path_prefixes(path).any(|prefix| self.exclude_path_prefixes.contains(prefix))
    }
}

pub(super) fn path_prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(move |(index, _)| &path[..index])
        .chain(iter::once(path))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    format: String,
    schema_version: u32,
    criteria: Criteria,
}

pub fn open_policy(path: &Path) -> Result<Criteria> {
    ensure!(
        path.is_absolute(),
        "Choose an absolute folder check policy path"
    );
    let context = || format!("Reading folder check policy {}", path.display());
    let file = File::open(path).with_context(context)?;
    ensure!(file.metadata()?.is_file(), "Choose a regular policy file");
    let mut bytes = Vec::new();
    file.take(MAX_POLICY_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(context)?;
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

pub fn write_policy(criteria: Criteria, mut output: &mut dyn Write) -> std::io::Result<()> {
    let policy = Policy {
        format: FORMAT.into(),
        schema_version: VERSION,
        criteria,
    };
    serde_json::to_writer_pretty(&mut output, &policy)?;
    writeln!(output)
}
