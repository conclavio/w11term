use super::offline::write_report;
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path,
    process::ExitCode,
};
use w11term::{
    diagnostic_text::ssh_endpoint,
    sftp::{FolderChange, FolderComparisonReport, FolderOrigin, VerifiedFolderFile},
};

#[path = "sftp_folder_check/policy.rs"]
mod policy;
use policy::{Criteria, Options, path_prefixes};

pub(super) const VERB: &str = "check-sftp-folder-comparison";
pub(super) const SAVE_POLICY_VERB: &str = "save-sftp-folder-check-policy";
pub(super) const HELP: &str = concat!(
    "w11term-cli check-sftp-folder-comparison REPORT [--policy PATH | CRITERIA] [--output-file PATH]\n",
    "Criteria options are --max-changed-paths N, --path-prefix RELATIVE, --exclude-path-prefix RELATIVE, ",
    "--require-matching-sha256 RELATIVE, --reference-root PATH, --current-root PATH, ",
    "--reference-destination LABEL, and --current-destination LABEL.",
);
pub(super) const SAVE_POLICY_HELP: &str = "w11term-cli save-sftp-folder-check-policy --output-file PATH [CRITERIA]\nUse the criteria options from check-sftp-folder-comparison --help.";

#[derive(Default)]
struct Evidence<'a> {
    metadata: Option<FolderChange>,
    sha256: Option<&'a VerifiedFolderFile>,
}

#[derive(Serialize)]
struct ChangedPath<'a> {
    path: &'a str,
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
enum RequiredSha256 {
    Match,
    Mismatch,
    Unavailable,
    Missing,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Passed,
    Exceeded,
    Inconclusive,
}

impl Status {
    fn exit_code(&self) -> ExitCode {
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
    ssh_destination: Option<&'a str>,
}

#[derive(Serialize)]
struct SourceIssue<'a> {
    side: &'static str,
    field: &'static str,
    expected: &'a str,
    recorded: Option<&'a str>,
}

#[derive(Serialize)]
struct CheckResult<'a> {
    format: &'static str,
    schema_version: u32,
    status: Status,
    criteria: &'a Criteria,
    reference: Source<'a>,
    current: Source<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    source_issues: Vec<SourceIssue<'a>>,
    report_has_matching_file_rows: bool,
    observed_paths: usize,
    changed_path_count: usize,
    changed_paths: Vec<ChangedPath<'a>>,
    needs_inspection_paths: Vec<&'a str>,
    unobserved_path_prefixes: BTreeSet<&'a str>,
    required_sha256: BTreeMap<&'a str, RequiredSha256>,
}

pub(super) fn save_policy(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let options = Options::parse(args)?;
    let output_file = options.output_file.context("Provide --output-file")?;
    options.validate_for_save()?;
    write_report(stdout, Some(output_file), |output| options.save(output))
}

pub(super) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (report, args) = args.split_first().context(HELP)?;
    let options = Options::parse(args)?;
    let output_file = options.output_file;
    let criteria = options.check_criteria()?;
    let report = FolderComparisonReport::open(&path::absolute(report)?)?;
    let endpoint = ssh_endpoint(&report.ssh.user, &report.ssh.host, report.ssh.port);
    let result = check_report(&report, &criteria, &endpoint);
    write_report(stdout, output_file, |output| {
        serde_json::to_writer_pretty(&mut *output, &result)?;
        writeln!(output)
    })?;
    Ok(result.status.exit_code())
}

fn check_report<'a>(
    report: &'a FolderComparisonReport,
    criteria: &'a Criteria,
    endpoint: &'a str,
) -> CheckResult<'a> {
    let comparison = &report.comparison;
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
    let (reference, current) = observed_sources(report, endpoint);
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
    } else if !source_issues.is_empty()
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
        observed_paths,
        changed_path_count: changed_paths.len(),
        changed_paths,
        needs_inspection_paths,
        unobserved_path_prefixes,
        required_sha256,
    }
}

fn observed_sources<'a>(
    report: &'a FolderComparisonReport,
    endpoint: &'a str,
) -> (Source<'a>, Source<'a>) {
    let comparison = &report.comparison;
    let reference_is_remote = comparison.reference_origin == FolderOrigin::Remote;
    let reference_destination =
        report.reference_destination.as_deref().or_else(|| {
            match &comparison.reference_saved_source {
                Some(source) => source.endpoint.as_deref(),
                None => reference_is_remote.then_some(endpoint),
            }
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
            ssh_destination: report.current_destination.as_deref().or(Some(endpoint)),
        },
    )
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
                observed.ssh_destination,
            ),
        ] {
            if let Some(expected) = expected
                && Some(expected) != recorded
            {
                issues.push(SourceIssue {
                    side,
                    field,
                    expected,
                    recorded,
                });
            }
        }
    }
    issues
}
