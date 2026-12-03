use super::scope::FolderComparisonScope;
use super::*;
use crate::sftp::{
    folder_check::DeploymentPolicy,
    text_preview::{PreviewLimit, read_local_bytes},
};
use std::{
    borrow::Cow,
    io::{self, Write},
};

const VERSION: u32 = 1;
const SCOPED_VERSION: u32 = 2;
const DEPLOYMENT_VERSION: u32 = 3;
pub(in crate::sftp) const REPORT_LIMIT: PreviewLimit = PreviewLimit {
    bytes: 64 * 1024 * 1024,
    name: "Folder comparison report",
    limit: "the 64 MiB folder comparison limit",
};

#[derive(Clone)]
pub struct FolderFileCheck {
    pub completed_at_unix_seconds: Option<u64>,
    pub digests: VerifiedFolderFile,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct FolderReportEndpoint<'a> {
    pub host: Cow<'a, str>,
    pub port: u16,
    pub user: Cow<'a, str>,
}

pub struct FolderComparisonReport {
    pub comparison: FolderComparison,
    pub deployment_policy: Option<DeploymentPolicy>,
    pub ssh: FolderReportEndpoint<'static>,
    pub reference_destination: Option<String>,
    pub current_destination: Option<String>,
    pub has_matching_file_rows: bool,
    pub checks: BTreeMap<String, FolderFileCheck>,
}

#[derive(Deserialize, Serialize)]
struct Report<'a> {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inventory_scope: Option<Cow<'a, FolderComparisonScope>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deployment_policy: Option<Cow<'a, DeploymentPolicy>>,
    ssh: FolderReportEndpoint<'a>,
    reference: Root<'a>,
    current: Root<'a>,
    counts: Counts,
    differences: Vec<Difference<'a>>,
    // Earlier schema-1 exports omitted individual files with matching metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matching_files: Option<Vec<MatchedFile<'a>>>,
    file_verifications: Vec<Verification<'a>>,
}

#[derive(Deserialize, Serialize)]
struct Root<'a> {
    origin: Cow<'a, str>,
    path: Cow<'a, str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_source: Option<Cow<'a, FolderReferenceSource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh_destination: Option<Cow<'a, str>>,
}

#[derive(Deserialize, Serialize)]
struct Counts {
    reference_only: usize,
    current_only: usize,
    type_changed: usize,
    metadata_changed: usize,
    needs_inspection: usize,
    matching: usize,
}

#[derive(Deserialize, Serialize)]
struct Entry<'a> {
    kind: Cow<'a, str>,
    size_bytes: Option<u64>,
    modified_unix_seconds: Option<u32>,
}

impl From<FolderEntry> for Entry<'_> {
    fn from(entry: FolderEntry) -> Self {
        Self {
            kind: entry.kind_key().into(),
            size_bytes: entry.size,
            modified_unix_seconds: entry.mtime,
        }
    }
}

impl Entry<'_> {
    fn decode(self) -> Result<FolderEntry> {
        let kind = match self.kind.as_ref() {
            "directory" => DIRECTORY,
            "file" => REGULAR,
            "symbolic_link" => SYMBOLIC_LINK,
            "windows_reparse_point" => WINDOWS_REPARSE,
            "fifo" => 0o010000,
            "character_device" => 0o020000,
            "block_device" => 0o060000,
            "socket" => 0o140000,
            "special" => WINDOWS_SPECIAL,
            _ => bail!("Unrecognized folder report entry type"),
        };
        ensure!(
            kind == REGULAR || (self.size_bytes.is_none() && self.modified_unix_seconds.is_none()),
            "Unexpected file metadata for a non-file entry"
        );
        Ok(FolderEntry {
            kind,
            size: self.size_bytes,
            mtime: self.modified_unix_seconds,
        })
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    ReferenceOnly,
    CurrentOnly,
    TypeChanged,
    MetadataChanged,
    NeedsInspection,
}

impl From<FolderChange> for Change {
    fn from(change: FolderChange) -> Self {
        match change {
            FolderChange::ReferenceOnly => Self::ReferenceOnly,
            FolderChange::CurrentOnly => Self::CurrentOnly,
            FolderChange::Type => Self::TypeChanged,
            FolderChange::Metadata => Self::MetadataChanged,
            FolderChange::Unknown => Self::NeedsInspection,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Difference<'a> {
    path: Cow<'a, str>,
    change: Change,
    reference: Option<Entry<'a>>,
    current: Option<Entry<'a>>,
}

#[derive(Deserialize, Serialize)]
struct MatchedFile<'a> {
    path: Cow<'a, str>,
    reference: Entry<'a>,
    current: Entry<'a>,
}

#[derive(Deserialize, Serialize)]
struct Verification<'a> {
    path: Cow<'a, str>,
    result: Cow<'a, str>,
    completed_at_unix_seconds: Option<u64>,
    reference_sha256: Cow<'a, str>,
    current_sha256: Cow<'a, str>,
}

pub fn write_folder_comparison_report(
    file: impl Write,
    endpoint: FolderReportEndpoint<'_>,
    comparison: &FolderComparison,
    checks: &BTreeMap<String, FolderFileCheck>,
    window_destinations: Option<(&str, &str)>,
) -> io::Result<()> {
    let destinations = window_destinations.map_or((None, None), |(reference, current)| {
        (Some(reference), Some(current))
    });
    write_report(file, endpoint, comparison, checks, destinations, None)
}

fn write_report(
    file: impl Write,
    endpoint: FolderReportEndpoint<'_>,
    comparison: &FolderComparison,
    checks: &BTreeMap<String, FolderFileCheck>,
    (reference_destination, current_destination): (Option<&str>, Option<&str>),
    deployment_policy: Option<&DeploymentPolicy>,
) -> io::Result<()> {
    if let Some(policy) = deployment_policy {
        validate_deployment_policy(policy, comparison.inventory_scope.as_ref())
            .map_err(io::Error::other)?;
    }
    let report = Report {
        schema_version: if deployment_policy.is_some() {
            DEPLOYMENT_VERSION
        } else if comparison.inventory_scope.is_some() {
            SCOPED_VERSION
        } else {
            VERSION
        },
        inventory_scope: comparison.inventory_scope.as_ref().map(Cow::Borrowed),
        deployment_policy: deployment_policy.map(Cow::Borrowed),
        ssh: endpoint,
        reference: Root {
            origin: match comparison.reference_origin {
                FolderOrigin::Remote => "remote",
                FolderOrigin::Windows => "windows",
            }
            .into(),
            path: comparison.reference_root.as_str().into(),
            saved_source: comparison
                .reference_saved_source
                .as_ref()
                .map(Cow::Borrowed),
            ssh_destination: reference_destination.map(Into::into),
        },
        current: Root {
            origin: "remote".into(),
            path: comparison.current_root.as_str().into(),
            saved_source: None,
            ssh_destination: current_destination.map(Into::into),
        },
        counts: Counts {
            reference_only: comparison.reference_only,
            current_only: comparison.current_only,
            type_changed: comparison.types_changed,
            metadata_changed: comparison.metadata_changed,
            needs_inspection: comparison.unknown,
            matching: comparison.matching,
        },
        differences: comparison
            .differences
            .iter()
            .map(|row| Difference {
                path: row.path.as_str().into(),
                change: row.change.into(),
                reference: row.reference.map(Entry::from),
                current: row.current.map(Entry::from),
            })
            .collect(),
        matching_files: Some(
            comparison
                .matching_files
                .iter()
                .map(|row| MatchedFile {
                    path: row.path.as_str().into(),
                    reference: row.reference.into(),
                    current: row.current.into(),
                })
                .collect(),
        ),
        file_verifications: checks
            .iter()
            .map(|(path, check)| Verification {
                path: path.as_str().into(),
                result: if check.digests.contents_match() {
                    "match"
                } else {
                    "different"
                }
                .into(),
                completed_at_unix_seconds: check.completed_at_unix_seconds,
                reference_sha256: check.digests.reference_sha256.as_str().into(),
                current_sha256: check.digests.current_sha256.as_str().into(),
            })
            .collect(),
    };
    let mut output = io::BufWriter::new(file);
    serde_json::to_writer_pretty(&mut output, &report)?;
    output.write_all(b"\n")?;
    output.flush()
}

impl FolderComparisonReport {
    pub fn write(&self, file: impl Write) -> io::Result<()> {
        write_report(
            file,
            FolderReportEndpoint {
                host: self.ssh.host.as_ref().into(),
                user: self.ssh.user.as_ref().into(),
                port: self.ssh.port,
            },
            &self.comparison,
            &self.checks,
            (
                self.reference_destination.as_deref(),
                self.current_destination.as_deref(),
            ),
            self.deployment_policy.as_ref(),
        )
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_local_bytes(path, &REPORT_LIMIT)?;
        Self::parse(&bytes)
    }

    pub(in crate::sftp) fn parse(bytes: &[u8]) -> Result<Self> {
        let wire: Report<'static> =
            serde_json::from_slice(bytes).context("Invalid folder comparison report")?;
        wire.decode()
    }
}

impl Report<'static> {
    fn decode(self) -> Result<FolderComparisonReport> {
        ensure!(
            matches!(
                self.schema_version,
                VERSION | SCOPED_VERSION | DEPLOYMENT_VERSION
            ),
            "Unsupported folder comparison report version {}",
            self.schema_version
        );
        let inventory_scope = self.inventory_scope.map(Cow::into_owned);
        let deployment_policy = self.deployment_policy.map(Cow::into_owned);
        ensure!(
            match self.schema_version {
                VERSION => inventory_scope.is_none() && deployment_policy.is_none(),
                SCOPED_VERSION =>
                    self.matching_files.is_some()
                        && inventory_scope.is_some()
                        && deployment_policy.is_none(),
                _ => self.matching_files.is_some() && deployment_policy.is_some(),
            },
            "Invalid scope or policy for folder comparison report version {}",
            self.schema_version
        );
        if let Some(scope) = &inventory_scope {
            ensure!(
                !scope.is_full(),
                "A full inventory must omit its path scope"
            );
            scope.validate()?;
        }
        if let Some(policy) = &deployment_policy {
            validate_deployment_policy(policy, inventory_scope.as_ref())?;
        }
        ensure!(
            self.ssh.port > 0
                && valid_label(&self.ssh.host, find::MAX_PATH_BYTES)
                && valid_label(&self.ssh.user, find::MAX_PATH_BYTES),
            "Invalid SSH destination in folder comparison report"
        );
        let origin = match self.reference.origin.as_ref() {
            "remote" => FolderOrigin::Remote,
            "windows" => FolderOrigin::Windows,
            _ => bail!("Unrecognized folder comparison reference origin"),
        };
        ensure!(
            self.current.origin == "remote"
                && valid_label(&self.current.path, find::MAX_PATH_BYTES)
                && valid_label(&self.reference.path, 128 * 1024)
                && self.current.saved_source.is_none()
                && self
                    .reference
                    .ssh_destination
                    .as_ref()
                    .is_none_or(|label| valid_label(label, 128 * 1024))
                && self
                    .current
                    .ssh_destination
                    .as_ref()
                    .is_none_or(|label| valid_label(label, 128 * 1024))
                && self
                    .reference
                    .saved_source
                    .as_ref()
                    .is_none_or(|source| source
                        .endpoint
                        .as_ref()
                        .is_none_or(|label| valid_label(label, 128 * 1024))),
            "Invalid folder source labels in comparison report"
        );
        let counts = self.counts;
        let has_matching_file_rows = self.matching_files.is_some();
        let matching_files = self.matching_files.unwrap_or_default();
        ensure!(
            counts.matching <= find::MAX_ENTRIES
                && self.differences.len() + counts.matching <= find::MAX_ENTRIES * 2
                && matching_files.len() <= counts.matching
                && self.file_verifications.len() <= find::MAX_ENTRIES,
            "Too many entries in folder comparison report"
        );
        let mut report = FolderComparison {
            reference_root: self.reference.path.into_owned(),
            current_root: self.current.path.into_owned(),
            reference_origin: origin,
            reference_saved_source: self.reference.saved_source.map(Cow::into_owned),
            matching: counts.matching,
            ..Default::default()
        };
        let mut seen = BTreeSet::new();
        let mut path_bytes = 0;
        let validate_scope = |path: &str| {
            ensure!(
                inventory_scope
                    .as_ref()
                    .is_none_or(|scope| scope.includes(path)),
                "Path {path:?} is outside the recorded inventory scope"
            );
            Ok(())
        };
        let mut add_path = |path: String| -> Result<String> {
            path_bytes += path.len();
            ensure!(
                path_bytes <= directory::MAX_NAME_BYTES * 2 && valid_comparison_file_path(&path),
                "Invalid relative path in folder comparison report"
            );
            validate_scope(&path)?;
            ensure!(
                seen.insert(path.clone()),
                "Duplicate path in folder comparison report"
            );
            Ok(path)
        };
        for row in self.differences {
            let path = add_path(row.path.into_owned())?;
            let reference = row.reference.map(Entry::decode).transpose()?;
            let current = row.current.map(Entry::decode).transpose()?;
            let change = match (row.change, reference, current) {
                (Change::ReferenceOnly, Some(_), None) => {
                    report.reference_only += 1;
                    FolderChange::ReferenceOnly
                }
                (Change::CurrentOnly, None, Some(_)) => {
                    report.current_only += 1;
                    FolderChange::CurrentOnly
                }
                (Change::TypeChanged, Some(_), Some(_)) => {
                    report.types_changed += 1;
                    FolderChange::Type
                }
                (Change::MetadataChanged, Some(before), Some(after))
                    if before.is_file() && after.is_file() =>
                {
                    report.metadata_changed += 1;
                    FolderChange::Metadata
                }
                (Change::NeedsInspection, Some(_), Some(_)) => {
                    report.unknown += 1;
                    FolderChange::Unknown
                }
                _ => bail!("Invalid difference in folder comparison report"),
            };
            report.differences.push(FolderDifference {
                path,
                change,
                reference,
                current,
            });
        }
        ensure!(
            report.reference_only == counts.reference_only
                && report.current_only == counts.current_only
                && report.types_changed == counts.type_changed
                && report.metadata_changed == counts.metadata_changed
                && report.unknown == counts.needs_inspection,
            "Folder comparison totals do not match the recorded differences"
        );
        for row in matching_files {
            let path = add_path(row.path.into_owned())?;
            let reference = row.reference.decode()?;
            let current = row.current.decode()?;
            ensure!(
                reference.is_file() && entry_change(reference, current).is_none(),
                "Invalid matching file metadata"
            );
            report.matching_files.push(FolderMatchedFile {
                path,
                reference,
                current,
            });
        }
        report
            .differences
            .sort_unstable_by(|a, b| a.path.cmp(&b.path));
        report
            .matching_files
            .sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let mut checks = BTreeMap::new();
        let mut check_path_bytes = 0;
        for row in self.file_verifications {
            let path = row.path.into_owned();
            check_path_bytes += path.len();
            ensure!(
                check_path_bytes <= directory::MAX_NAME_BYTES && valid_comparison_file_path(&path),
                "Invalid file check path in folder comparison report"
            );
            validate_scope(&path)?;
            let digests = VerifiedFolderFile {
                reference_sha256: normalize_sha256(&row.reference_sha256)?,
                current_sha256: normalize_sha256(&row.current_sha256)?,
            };
            ensure!(
                row.result
                    == if digests.contents_match() {
                        "match"
                    } else {
                        "different"
                    },
                "File check result differs from its saved SHA-256 digests"
            );
            ensure!(
                checks
                    .insert(
                        path,
                        FolderFileCheck {
                            completed_at_unix_seconds: row.completed_at_unix_seconds,
                            digests,
                        }
                    )
                    .is_none(),
                "Duplicate file check in folder comparison report"
            );
        }
        report.inventory_scope = inventory_scope;
        Ok(FolderComparisonReport {
            comparison: report,
            deployment_policy,
            ssh: self.ssh,
            reference_destination: self.reference.ssh_destination.map(Cow::into_owned),
            current_destination: self.current.ssh_destination.map(Cow::into_owned),
            has_matching_file_rows,
            checks,
        })
    }
}

fn validate_deployment_policy(
    policy: &DeploymentPolicy,
    inventory_scope: Option<&FolderComparisonScope>,
) -> Result<()> {
    policy.validate()?;
    let policy_scope = policy.criteria.inventory_scope();
    ensure!(
        inventory_scope.map_or_else(|| policy_scope.is_full(), |scope| scope == &policy_scope),
        "Recorded deployment policy scope differs from the captured scope"
    );
    Ok(())
}

fn valid_label(text: &str, limit: usize) -> bool {
    !text.is_empty() && text.len() <= limit && !text.contains('\0')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn encoded() -> Result<Vec<u8>> {
        let stable = FolderEntry {
            kind: REGULAR,
            size: Some(3),
            mtime: Some(1_700_000_000),
        };
        let change = FolderEntry {
            size: Some(5),
            ..stable
        };
        let report = FolderComparison {
            reference_root: "/reference".into(),
            current_root: "/current".into(),
            matching: 1,
            metadata_changed: 1,
            differences: vec![FolderDifference {
                path: "Changed/雪.txt".into(),
                change: FolderChange::Metadata,
                reference: Some(stable),
                current: Some(change),
            }],
            matching_files: vec![FolderMatchedFile {
                path: "same-metadata.txt".into(),
                reference: stable,
                current: stable,
            }],
            ..Default::default()
        };
        let checks = BTreeMap::from([(
            "same-metadata.txt".into(),
            FolderFileCheck {
                completed_at_unix_seconds: Some(1_700_000_005),
                digests: VerifiedFolderFile {
                    reference_sha256: "a".repeat(64),
                    current_sha256: "b".repeat(64),
                },
            },
        )]);
        let mut bytes = Vec::new();
        write_folder_comparison_report(
            &mut bytes,
            FolderReportEndpoint {
                host: "current.example".into(),
                port: 22,
                user: "ops".into(),
            },
            &report,
            &checks,
            Some(("ops@reference.example:22", "ops@current.example:22")),
        )?;
        Ok(bytes)
    }

    #[test]
    fn reopens_both_current_and_earlier_schema_one_reports() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("report.json");
        let bytes = encoded()?;
        fs::write(&path, &bytes)?;
        let report = FolderComparisonReport::open(&path)?;
        assert_eq!(
            report.reference_destination.as_deref(),
            Some("ops@reference.example:22")
        );
        assert_eq!(
            report.current_destination.as_deref(),
            Some("ops@current.example:22")
        );
        assert_eq!(report.comparison.differences[0].path, "Changed/雪.txt");
        assert_eq!(
            report.comparison.differences[0].current.unwrap().size,
            Some(5)
        );
        assert!(report.has_matching_file_rows);
        assert_eq!(
            report.comparison.matching_files[0].path,
            "same-metadata.txt"
        );
        assert_eq!(
            report.checks["same-metadata.txt"].digests.reference_sha256,
            "a".repeat(64)
        );

        let mut legacy: Value = serde_json::from_slice(&bytes)?;
        legacy.as_object_mut().unwrap().remove("matching_files");
        fs::write(&path, serde_json::to_vec(&legacy)?)?;
        let legacy = FolderComparisonReport::open(&path)?;
        assert!(!legacy.has_matching_file_rows);
        assert!(legacy.comparison.matching_files.is_empty());
        assert_eq!(legacy.comparison.matching, 1);
        assert!(legacy.checks.contains_key("same-metadata.txt"));
        Ok(())
    }

    #[test]
    fn rejects_unversioned_scope_and_paths_outside_scope() -> Result<()> {
        let mut document: Value = serde_json::from_slice(&encoded()?)?;
        document["inventory_scope"] = json!({
            "path_prefixes": ["Changed"],
            "exclude_path_prefixes": []
        });
        let decode = |document: &Value| -> Result<FolderComparisonReport> {
            serde_json::from_value::<Report<'static>>(document.clone())?.decode()
        };
        assert!(decode(&document).is_err());
        document["schema_version"] = json!(2);
        let Err(error) = decode(&document) else {
            panic!("accepted out-of-scope matching row")
        };
        assert!(
            error
                .to_string()
                .contains("outside the recorded inventory scope")
        );
        document["matching_files"] = json!([]);
        document["counts"]["matching"] = json!(0);
        let Err(error) = decode(&document) else {
            panic!("accepted out-of-scope digest")
        };
        assert!(
            error
                .to_string()
                .contains("outside the recorded inventory scope")
        );
        document["file_verifications"] = json!([]);
        let report = decode(&document)?;
        assert!(
            report
                .comparison
                .inventory_scope
                .unwrap()
                .includes("Changed/雪.txt")
        );
        Ok(())
    }

    #[test]
    fn rejects_inconsistent_or_oversized_reports() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("report.json");
        let valid: Value = serde_json::from_slice(&encoded()?)?;
        let mut bad_version = valid.clone();
        bad_version["schema_version"] = json!(2);
        let mut bad_counts = valid.clone();
        bad_counts["counts"]["metadata_changed"] = json!(0);
        let mut bad_path = valid.clone();
        bad_path["differences"][0]["path"] = json!("../outside");
        let mut bad_digest = valid;
        bad_digest["file_verifications"][0]["current_sha256"] = json!("incomplete");
        for bad in [bad_version, bad_counts, bad_path, bad_digest] {
            fs::write(&path, serde_json::to_vec(&bad)?)?;
            assert!(FolderComparisonReport::open(&path).is_err());
        }
        fs::File::create(&path)?.set_len(REPORT_LIMIT.bytes + 1)?;
        assert!(
            FolderComparisonReport::open(&path)
                .err()
                .unwrap()
                .to_string()
                .contains("64 MiB")
        );
        Ok(())
    }

    #[test]
    fn deployment_schema_requires_the_policy_and_its_exact_capture_scope() -> Result<()> {
        let decode = |document: &Value| -> Result<FolderComparisonReport> {
            serde_json::from_value::<Report<'static>>(document.clone())?.decode()
        };
        let mut document: Value = serde_json::from_slice(&encoded()?)?;
        document["schema_version"] = json!(3);
        assert!(decode(&document).is_err());
        document["deployment_policy"] = json!({
            "name": "approved.json",
            "criteria": {"max_changed_paths": 2}
        });
        let report = decode(&document)?;
        assert!(report.comparison.inventory_scope.is_none());
        let policy = report.deployment_policy.as_ref().unwrap();
        assert_eq!(policy.name(), "approved.json");
        assert_eq!(policy.criteria.max_changed_paths, 2);

        let mut bytes = Vec::new();
        report.write(&mut bytes)?;
        let round_trip: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(round_trip["schema_version"], 3);
        assert_eq!(
            round_trip["deployment_policy"]["criteria"]["max_changed_paths"],
            2
        );

        document["deployment_policy"]["criteria"]["path_prefixes"] = json!(["Changed"]);
        let Err(error) = decode(&document) else {
            panic!("accepted a policy for a different scope")
        };
        assert!(error.to_string().contains("policy scope differs"));
        document["deployment_policy"]["criteria"]["path_prefixes"] = json!([]);
        document["schema_version"] = json!(1);
        assert!(decode(&document).is_err());
        Ok(())
    }
}
