//! Validation and per-host baselines for SSH file comparison exports.
use super::{
    TEXT_PREVIEW_MAX_BYTES, normalize_sha256,
    text_preview::{PreviewLimit, read_local_bytes},
    validate_group_upload_path,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const MAX_HOSTS: usize = 64;
pub const HASH_LIMIT: u64 = 64 * 1024 * 1024;
const LIMIT: PreviewLimit = PreviewLimit {
    bytes: 4 * 1024 * 1024,
    name: "SSH group file comparison",
    limit: "the 4 MiB comparison report limit",
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    schema_version: u32,
    kind: String,
    pub remote_path: String,
    mode: Mode,
    pub completed_at: String,
    pub first_completed_at: Option<String>,
    pub expected_sha256: Option<String>,
    counts: Counts,
    pub hosts: Vec<Host>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Text,
    Sha256,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    hosts: usize,
    readable: usize,
    unavailable: usize,
    versions: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub pane_id: u64,
    display_name: String,
    pub address: String,
    reviewed_generation: Option<u64>,
    status: String,
    version: Option<usize>,
    pub current: Option<Fingerprint>,
    matches_expected: Option<bool>,
    pub first: Option<Fingerprint>,
    change: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Fingerprint {
    pub bytes: u64,
    pub sha256: String,
}

/// The latest samples from an earlier report, arranged in the current roster's order.
pub struct FileBaseline {
    pub completed_at: String,
    pub files: Vec<Option<Fingerprint>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChange {
    Same,
    Changed,
    Lost,
    Recovered,
    Unavailable,
}

impl FileChange {
    pub fn between(previous: Option<&Fingerprint>, current: Option<(u64, &str)>) -> Self {
        match (previous, current) {
            (Some(old), Some((bytes, sha256))) if old.bytes == bytes && old.sha256 == sha256 => {
                Self::Same
            }
            (Some(_), Some(_)) => Self::Changed,
            (Some(_), None) => Self::Lost,
            (None, Some(_)) => Self::Recovered,
            (None, None) => Self::Unavailable,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Same => "unchanged",
            Self::Changed => "changed",
            Self::Lost => "lost",
            Self::Recovered => "recovered",
            Self::Unavailable => "unavailable",
        }
    }
}

impl Report {
    pub fn into_baseline(self, remote_path: &str, addresses: &[String]) -> Result<FileBaseline> {
        ensure!(
            self.remote_path == remote_path,
            "The saved report is for a different remote file"
        );
        let mut saved = BTreeMap::new();
        for host in self.hosts {
            ensure!(
                saved.insert(host.address, host.current).is_none(),
                "The saved report repeats an SSH address"
            );
        }
        ensure!(
            addresses.iter().collect::<BTreeSet<_>>().len() == addresses.len(),
            "Choose only one pane per SSH address to compare with a saved report"
        );
        let mismatch = "The saved report must cover exactly the same SSH addresses";
        ensure!(saved.len() == addresses.len(), "{mismatch}");
        let files = addresses
            .iter()
            .map(|address| saved.remove(address).context(mismatch))
            .collect::<Result<_>>()?;
        Ok(FileBaseline {
            completed_at: self.completed_at,
            files,
        })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let data = read_local_bytes(path, &LIMIT)?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        ensure!(
            data.len() as u64 <= LIMIT.bytes,
            "File comparison report is too large"
        );
        let report: Self =
            serde_json::from_slice(data).context("Invalid SSH group file comparison")?;
        report.validate()?;
        Ok(report)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.kind == "ssh-group-file-comparison" && self.schema_version == 1,
            "Unsupported SSH group file comparison"
        );
        ensure!(
            self.remote_path.starts_with('/'),
            "Expected an absolute remote path"
        );
        validate_group_upload_path(&self.remote_path)?;
        ensure!(
            (2..=MAX_HOSTS).contains(&self.hosts.len()),
            "Invalid SSH host count"
        );
        chrono::DateTime::parse_from_rfc3339(&self.completed_at)
            .context("Invalid completion time")?;
        if let Some(first) = &self.first_completed_at {
            chrono::DateTime::parse_from_rfc3339(first).context("Invalid first completion time")?;
        }
        if let Some(expected) = &self.expected_sha256 {
            ensure!(
                self.mode == Mode::Sha256 && normalize_sha256(expected)? == *expected,
                "Invalid expected digest"
            );
        }
        let max = match self.mode {
            Mode::Text => TEXT_PREVIEW_MAX_BYTES as u64,
            Mode::Sha256 => HASH_LIMIT,
        };
        let mut panes = BTreeSet::new();
        let mut versions = BTreeMap::new();
        let mut readable = 0;
        for host in &self.hosts {
            ensure!(
                host.pane_id > 0 && panes.insert(host.pane_id),
                "Invalid or repeated pane ID"
            );
            ensure!(
                !host.address.trim().is_empty()
                    && !host.address.chars().any(char::is_control)
                    && !host.display_name.is_empty()
                    && !host.display_name.contains('\0'),
                "Invalid host label or address"
            );
            ensure!(
                host.reviewed_generation != Some(0)
                    && (host.reviewed_generation.is_some()
                        || (host.current.is_none() && host.first.is_none())),
                "Missing or invalid reviewed SSH generation"
            );
            for file in host.first.iter().chain(&host.current) {
                ensure!(
                    file.bytes <= max && normalize_sha256(&file.sha256)? == file.sha256,
                    "Invalid file fingerprint"
                );
            }
            let expected_version = host.current.as_ref().map(|file| {
                readable += 1;
                let next = versions.len() + 1;
                *versions.entry(file).or_insert(next)
            });
            let expected_status = if host.current.is_some() {
                "readable"
            } else {
                "unavailable"
            };
            let matched = self
                .expected_sha256
                .as_ref()
                .zip(host.current.as_ref())
                .map(|(digest, file)| *digest == file.sha256);
            ensure!(
                host.version == expected_version
                    && host.status == expected_status
                    && host.matches_expected == matched,
                "Inconsistent file result for pane {}",
                host.pane_id
            );
            let change = self.first_completed_at.as_ref().map(|_| {
                FileChange::between(
                    host.first.as_ref(),
                    host.current
                        .as_ref()
                        .map(|file| (file.bytes, file.sha256.as_str())),
                )
                .name()
            });
            ensure!(
                host.change.as_deref() == change && (change.is_some() || host.first.is_none()),
                "Inconsistent file history for pane {}",
                host.pane_id
            );
        }
        ensure!(
            self.counts.hosts == panes.len()
                && self.counts.readable == readable
                && self.counts.unavailable == panes.len() - readable
                && self.counts.versions == versions.len(),
            "Inconsistent SSH group comparison counts"
        );
        Ok(())
    }
}
