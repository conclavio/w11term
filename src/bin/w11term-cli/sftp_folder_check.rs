use super::offline::write_report;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    iter, path,
    process::ExitCode,
};
use w11term::{
    diagnostic_text::ssh_endpoint,
    sftp::{
        FolderChange, FolderComparisonReport, FolderOrigin, VerifiedFolderFile,
        valid_comparison_file_path,
    },
};

pub(super) const VERB: &str = "check-sftp-folder-comparison";
pub(super) const HELP: &str = "w11term-cli check-sftp-folder-comparison REPORT [--max-changed-paths N] [--path-prefix RELATIVE]... [--exclude-path-prefix RELATIVE]... [--require-matching-sha256 RELATIVE]... [--output-file PATH]";

#[derive(Default, Serialize)]
struct Criteria<'a> {
    max_changed_paths: usize,
    path_prefixes: BTreeSet<&'a str>,
    exclude_path_prefixes: BTreeSet<&'a str>,
    require_matching_sha256: BTreeSet<&'a str>,
}

struct Input<'a> {
    report: &'a str,
    output_file: Option<&'a str>,
    criteria: Criteria<'a>,
}

impl<'a> Input<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let (report, args) = args.split_first().context(HELP)?;
        let mut output_file = None;
        let mut max_changed_paths = None;
        let mut criteria = Criteria::default();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .with_context(|| format!("{flag} needs a value"))?;
            match flag {
                "--max-changed-paths" => {
                    ensure!(max_changed_paths.is_none(), "{flag} can only be set once");
                    max_changed_paths = Some(
                        value
                            .parse::<usize>()
                            .with_context(|| format!("{flag} needs a whole number of paths"))?,
                    );
                }
                "--output-file" => {
                    ensure!(output_file.is_none(), "{flag} can only be set once");
                    ensure!(!value.is_empty(), "{flag} needs a path");
                    output_file = Some(value);
                }
                "--path-prefix" | "--exclude-path-prefix" | "--require-matching-sha256" => {
                    ensure!(
                        valid_comparison_file_path(value),
                        "{flag} needs a relative SFTP path"
                    );
                    let paths = match flag {
                        "--path-prefix" => &mut criteria.path_prefixes,
                        "--exclude-path-prefix" => &mut criteria.exclude_path_prefixes,
                        _ => &mut criteria.require_matching_sha256,
                    };
                    paths.insert(value);
                }
                _ => bail!("Unknown option {flag}"),
            }
        }
        criteria.max_changed_paths = max_changed_paths.unwrap_or_default();
        for path in &criteria.require_matching_sha256 {
            ensure!(
                criteria.includes(path),
                "Required SHA-256 path {path:?} falls outside the selected scope"
            );
        }
        Ok(Self {
            report,
            output_file,
            criteria,
        })
    }
}

impl Criteria<'_> {
    fn includes(&self, path: &str) -> bool {
        (self.path_prefixes.is_empty()
            || path_prefixes(path).any(|prefix| self.path_prefixes.contains(prefix)))
            && !path_prefixes(path).any(|prefix| self.exclude_path_prefixes.contains(prefix))
    }
}

fn path_prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(move |(index, _)| &path[..index])
        .chain(iter::once(path))
}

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
struct CheckResult<'a> {
    format: &'static str,
    schema_version: u32,
    status: Status,
    criteria: &'a Criteria<'a>,
    reference: Source<'a>,
    current: Source<'a>,
    report_has_matching_file_rows: bool,
    observed_paths: usize,
    changed_path_count: usize,
    changed_paths: Vec<ChangedPath<'a>>,
    needs_inspection_paths: Vec<&'a str>,
    unobserved_path_prefixes: BTreeSet<&'a str>,
    required_sha256: BTreeMap<&'a str, RequiredSha256>,
}

pub(super) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let input = Input::parse(args)?;
    let report = FolderComparisonReport::open(&path::absolute(input.report)?)?;
    let endpoint = ssh_endpoint(&report.ssh.user, &report.ssh.host, report.ssh.port);
    let result = check_report(&report, &input.criteria, &endpoint);
    write_report(stdout, input.output_file, |output| {
        serde_json::to_writer_pretty(&mut *output, &result)?;
        writeln!(output)
    })?;
    Ok(result.status.exit_code())
}

fn check_report<'a>(
    report: &'a FolderComparisonReport,
    criteria: &'a Criteria<'a>,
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

    let mut unobserved_path_prefixes = criteria.path_prefixes.clone();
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
        .map(|&path| {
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
    let status = if changed_paths.len() > criteria.max_changed_paths
        || required_sha256.values().any(|result| {
            matches!(
                result,
                RequiredSha256::Mismatch | RequiredSha256::Unavailable
            )
        }) {
        Status::Exceeded
    } else if !needs_inspection_paths.is_empty()
        || !unobserved_path_prefixes.is_empty()
        || required_sha256
            .values()
            .any(|result| *result == RequiredSha256::Missing)
    {
        Status::Inconclusive
    } else {
        Status::Passed
    };

    let reference_is_remote = comparison.reference_origin == FolderOrigin::Remote;
    let reference_destination =
        report.reference_destination.as_deref().or_else(|| {
            match &comparison.reference_saved_source {
                Some(source) => source.endpoint.as_deref(),
                None => reference_is_remote.then_some(endpoint),
            }
        });
    CheckResult {
        format: "w11term-sftp-folder-comparison-check",
        schema_version: 1,
        status,
        criteria,
        reference: Source {
            origin: if reference_is_remote {
                "remote"
            } else {
                "windows"
            },
            path: &comparison.reference_root,
            ssh_destination: reference_destination,
        },
        current: Source {
            origin: "remote",
            path: &comparison.current_root,
            ssh_destination: report.current_destination.as_deref().or(Some(endpoint)),
        },
        report_has_matching_file_rows: report.has_matching_file_rows,
        observed_paths,
        changed_path_count: changed_paths.len(),
        changed_paths,
        needs_inspection_paths,
        unobserved_path_prefixes,
        required_sha256,
    }
}
