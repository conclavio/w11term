use super::{
    FolderChange, FolderComparisonReport, FolderComparisonScope, FolderOrigin, VerifiedFolderFile,
    folder_comparison::scope::path_prefixes,
};
use crate::diagnostic_text::ssh_endpoint;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::ExitCode,
};

mod policy;
pub(super) use policy::MAX_POLICY_BYTES;
pub use policy::{
    Criteria, DeploymentPolicy, SourcePolicy, open_policy, open_policy_input, write_policy,
};

#[derive(Default)]
struct Evidence<'a> {
    metadata: Option<FolderChange>,
    sha256: Option<&'a VerifiedFolderFile>,
}

#[derive(Serialize)]
pub struct ChangedPath<'a> {
    pub path: &'a str,
    metadata_change: Option<&'static str>,
    sha256: Option<&'a VerifiedFolderFile>,
}

impl<'a> Evidence<'a> {
    fn changed_path(self, path: &'a str) -> Option<ChangedPath<'a>> {
        let metadata_change = self.metadata.map(|change| match change {
            FolderChange::ReferenceOnly => "reference_only",
            FolderChange::CurrentOnly => "current_only",
            FolderChange::Type => "type_changed",
            FolderChange::Metadata => "metadata_changed",
            FolderChange::Unknown => "needs_inspection",
        });
        let changed_metadata =
            matches!(self.metadata, Some(change) if change != FolderChange::Unknown);
        let changed_content = self.sha256.is_some_and(|digests| !digests.contents_match());
        (changed_metadata || changed_content).then_some(ChangedPath {
            path,
            metadata_change,
            sha256: self.sha256,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredSha256 {
    Match,
    Mismatch,
    Unavailable,
    Missing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Passed,
    Exceeded,
    Inconclusive,
}

impl Status {
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::Passed => ExitCode::SUCCESS,
            Self::Exceeded => ExitCode::from(2),
            Self::Inconclusive => ExitCode::FAILURE,
        }
    }
}

#[derive(Serialize)]
struct Source<'a> {
    origin: &'static str,
    path: &'a str,
    ssh_destination: Option<String>,
}

#[derive(Serialize)]
pub struct SourceIssue<'a> {
    pub side: &'static str,
    pub field: &'static str,
    pub expected: &'a str,
    pub recorded: Option<String>,
}

impl<'a> SourceIssue<'a> {
    pub(super) fn check(
        side: &'static str,
        field: &'static str,
        expected: Option<&'a str>,
        recorded: Option<&str>,
    ) -> Option<Self> {
        let expected = expected?;
        (Some(expected) != recorded).then(|| Self {
            side,
            field,
            expected,
            recorded: recorded.map(str::to_owned),
        })
    }
}

#[derive(Serialize)]
pub struct CheckResult<'a> {
    format: &'static str,
    schema_version: u32,
    pub status: Status,
    criteria: &'a Criteria,
    reference: Source<'a>,
    current: Source<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_issues: Vec<SourceIssue<'a>>,
    report_has_matching_file_rows: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    report_inventory_scope: Option<&'a FolderComparisonScope>,
    pub scope_covered: bool,
    pub observed_paths: usize,
    pub changed_path_count: usize,
    pub changed_paths: Vec<ChangedPath<'a>>,
    pub needs_inspection_paths: Vec<&'a str>,
    pub unobserved_path_prefixes: BTreeSet<&'a str>,
    pub required_sha256: BTreeMap<&'a str, RequiredSha256>,
}

impl CheckResult<'_> {
    pub fn summary_line(&self) -> String {
        format!(
            "{} paths observed · {} changed · Limit {}",
            self.observed_paths, self.changed_path_count, self.criteria.max_changed_paths
        )
    }

    pub fn finding_lines(&self) -> impl Iterator<Item = String> + '_ {
        let coverage = (!self.scope_covered)
            .then(|| "The policy extends beyond the saved report’s scope.".into());
        let sources = self.source_issues.iter().map(|issue| {
            let source = if issue.side == "reference" {
                "Reference"
            } else {
                "Current"
            };
            let field = if issue.field == "path" {
                "folder"
            } else {
                "SSH destination"
            };
            let recorded = issue.recorded.as_deref().unwrap_or("missing");
            format!(
                "{source} {field} · Expected {} · Recorded {recorded}",
                issue.expected
            )
        });
        let failed_hashes = self.required_sha256.iter().filter_map(|(path, result)| {
            let outcome = match result {
                RequiredSha256::Mismatch => "SHA-256 differs",
                RequiredSha256::Unavailable => "A regular file is missing",
                RequiredSha256::Missing => "No recorded SHA-256 check",
                RequiredSha256::Match => return None,
            };
            Some(format!("{outcome} · {path}"))
        });
        coverage
            .into_iter()
            .chain(sources)
            .chain(failed_hashes)
            .chain(
                self.unobserved_path_prefixes
                    .iter()
                    .map(|path| format!("No recorded paths under · {path}")),
            )
            .chain(
                self.needs_inspection_paths
                    .iter()
                    .map(|path| format!("Needs inspection · {path}")),
            )
            .chain(
                self.changed_paths
                    .iter()
                    .map(|change| format!("Changed path · {}", change.path)),
            )
            .chain(
                self.required_sha256
                    .iter()
                    .filter(|(_, result)| **result == RequiredSha256::Match)
                    .map(|(path, _)| format!("SHA-256 matches · {path}")),
            )
    }
}

pub fn evaluate<'a>(report: &'a FolderComparisonReport, criteria: &'a Criteria) -> CheckResult<'a> {
    let comparison = &report.comparison;
    let report_inventory_scope = comparison.inventory_scope.as_ref();
    let scope_covered =
        report_inventory_scope.is_none_or(|scope| scope.covers(&criteria.inventory_scope()));
    let mut evidence = BTreeMap::<&str, Evidence>::new();
    for row in &comparison.differences {
        evidence.entry(&row.path).or_default().metadata = Some(row.change);
    }
    for row in &comparison.matching_files {
        evidence.entry(&row.path).or_default();
    }
    for (path, check) in &report.checks {
        evidence.entry(path).or_default().sha256 = Some(&check.digests);
    }

    let mut unobserved_path_prefixes: BTreeSet<_> =
        criteria.path_prefixes.iter().map(String::as_str).collect();
    let mut changed_paths = Vec::new();
    let mut needs_inspection_paths = Vec::new();
    let mut observed_paths = 0;
    for (path, evidence) in evidence
        .into_iter()
        .filter(|(path, _)| criteria.includes(path))
    {
        observed_paths += 1;
        for prefix in path_prefixes(path) {
            unobserved_path_prefixes.remove(prefix);
        }
        let unknown = evidence.metadata == Some(FolderChange::Unknown);
        if let Some(changed) = evidence.changed_path(path) {
            changed_paths.push(changed);
        } else if unknown {
            needs_inspection_paths.push(path);
        }
    }
    let required_sha256: BTreeMap<_, _> = criteria
        .require_matching_sha256
        .iter()
        .map(|path| {
            let path = path.as_str();
            let outcome = match report.checks.get(path) {
                Some(check) if check.digests.contents_match() => RequiredSha256::Match,
                Some(_) => RequiredSha256::Mismatch,
                None if comparison
                    .differences
                    .binary_search_by(|row| row.path.as_str().cmp(path))
                    .is_ok_and(|index| {
                        let row = &comparison.differences[index];
                        row.reference.is_none_or(|entry| !entry.is_file())
                            || row.current.is_none_or(|entry| !entry.is_file())
                    }) =>
                {
                    RequiredSha256::Unavailable
                }
                None => RequiredSha256::Missing,
            };
            (path, outcome)
        })
        .collect();
    let (reference, current) = observed_sources(report);
    let source_issues = check_sources(&reference, &current, criteria);
    let status = if source_issues.iter().any(|issue| issue.recorded.is_some())
        || changed_paths.len() > criteria.max_changed_paths
        || required_sha256.values().any(|result| {
            matches!(
                result,
                RequiredSha256::Mismatch | RequiredSha256::Unavailable
            )
        }) {
        Status::Exceeded
    } else if !scope_covered
        || !source_issues.is_empty()
        || !needs_inspection_paths.is_empty()
        || !unobserved_path_prefixes.is_empty()
        || required_sha256
            .values()
            .any(|result| *result == RequiredSha256::Missing)
    {
        Status::Inconclusive
    } else {
        Status::Passed
    };

    CheckResult {
        format: "w11term-sftp-folder-comparison-check",
        schema_version: 1,
        status,
        criteria,
        reference,
        current,
        source_issues,
        report_has_matching_file_rows: report.has_matching_file_rows,
        report_inventory_scope,
        scope_covered,
        observed_paths,
        changed_path_count: changed_paths.len(),
        changed_paths,
        needs_inspection_paths,
        unobserved_path_prefixes,
        required_sha256,
    }
}

fn observed_sources(report: &FolderComparisonReport) -> (Source<'_>, Source<'_>) {
    let comparison = &report.comparison;
    let reference_is_remote = comparison.reference_origin == FolderOrigin::Remote;
    let endpoint = ssh_endpoint(&report.ssh.user, &report.ssh.host, report.ssh.port);
    let reference_destination = report
        .reference_destination
        .clone()
        .or_else(|| match &comparison.reference_saved_source {
            Some(source) => source.endpoint.clone(),
            None => reference_is_remote.then(|| endpoint.clone()),
        });
    (
        Source {
            origin: if reference_is_remote {
                "remote"
            } else {
                "windows"
            },
            path: &comparison.reference_root,
            ssh_destination: reference_destination,
        },
        Source {
            origin: "remote",
            path: &comparison.current_root,
            ssh_destination: report.current_destination.clone().or(Some(endpoint)),
        },
    )
}

pub fn recorded_sources(report: &FolderComparisonReport) -> (SourcePolicy, SourcePolicy) {
    let (reference, current) = observed_sources(report);
    let expectation = |source: Source<'_>| SourcePolicy {
        root: Some(source.path.into()),
        destination: source.ssh_destination,
    };
    (expectation(reference), expectation(current))
}

fn check_sources<'a>(
    reference: &Source<'a>,
    current: &Source<'a>,
    criteria: &'a Criteria,
) -> Vec<SourceIssue<'a>> {
    let mut issues = Vec::new();
    for (side, observed, expected) in [
        ("reference", reference, &criteria.reference),
        ("current", current, &criteria.current),
    ] {
        for (field, expected, recorded) in [
            ("path", expected.root.as_deref(), Some(observed.path)),
            (
                "ssh_destination",
                expected.destination.as_deref(),
                observed.ssh_destination.as_deref(),
            ),
        ] {
            issues.extend(SourceIssue::check(side, field, expected, recorded));
        }
    }
    issues
}
