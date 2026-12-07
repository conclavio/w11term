use super::{check_exit_code, offline};
use crate::diagnostics::read_capture_flags;
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    num::NonZeroU64,
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{
        DockerPeakEvidenceRequest, DockerPeakEvidenceSource, DockerUsageRepeatRequest, Request,
    },
    ssh::health::{
        ContainerId,
        saved::docker_usage::{
            Archive, ArchiveView, Budget, Recording, RecordingArchive, RecordingArchiveView,
            RecordingComparisonOptions, Report, Scope, Selection, Sort,
        },
        validate_record_duration,
    },
};

pub(crate) const VERB: &str = "compare-docker-usage";
pub(crate) const HELP: &str = concat!(
    "w11term-cli compare-docker-usage (BEFORE AFTER | ARCHIVE) ",
    "[--sort cpu|memory|memory-limit] [--filter QUERY] [--changes-only | --all] ",
    "[--archive] [--output-file PATH]"
);
pub(crate) const CHECK_VERB: &str = "check-docker-usage";
pub(crate) const CHECK_HELP: &str = concat!(
    "w11term-cli check-docker-usage (BEFORE AFTER | ARCHIVE) ",
    "[--max-cpu-increase-pp N] [--max-memory-increase-bytes N] ",
    "[--max-memory-limit-increase-pp N] [--filter QUERY] [--output-file PATH]"
);
pub(crate) const CHECK_RECORDING_VERB: &str = "check-docker-usage-recording";
pub(crate) const CHECK_RECORDING_HELP: &str = concat!(
    "w11term-cli check-docker-usage-recording RECORDING ",
    "[--max-cpu-percent N] [--max-memory-bytes N] [--max-memory-limit-percent N] ",
    "[--filter QUERY] [--output-file PATH]"
);
pub(crate) const COMPARE_RECORDINGS_VERB: &str = "compare-docker-usage-recordings";
pub(crate) const COMPARE_RECORDINGS_HELP: &str = concat!(
    "w11term-cli compare-docker-usage-recordings (BEFORE AFTER | ARCHIVE) ",
    "[--sort cpu|memory|memory-limit] [--filter QUERY] ",
    "[--match-replacements-by-name | --match-by-id] [--archive] [--output-file PATH]"
);
pub(crate) const CHECK_RECORDINGS_VERB: &str = "check-docker-usage-recordings";
pub(crate) const CHECK_RECORDINGS_HELP: &str = concat!(
    "w11term-cli check-docker-usage-recordings (BEFORE AFTER | ARCHIVE) ",
    "[--max-cpu-increase-pp N] [--max-memory-increase-bytes N] ",
    "[--max-memory-limit-increase-pp N] [--filter QUERY] [--sort cpu|memory|memory-limit] ",
    "[--match-replacements-by-name | --match-by-id] [--output-file PATH]\n",
    "Provide at least one increase limit, or omit limits to replay a checked archive."
);
pub(crate) const PEAK_EVIDENCE_VERB: &str = "compare-ssh-docker-peak-evidence";
pub(crate) const PEAK_EVIDENCE_HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-ssh-docker-peak-evidence (BEFORE AFTER | ARCHIVE) ",
    "--pane ID [--connection-generation N] --before-id FULL_ID [--after-id FULL_ID] ",
    "(--logs | --events) (--max-cpu-increase-pp N | --max-memory-increase-bytes N | ",
    "--max-memory-limit-increase-pp N) --output-file PATH"
);
pub(crate) const CAPTURE_VERB: &str = "ssh-docker-usage-snapshot";
pub(crate) const CAPTURE_HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-docker-usage-snapshot --pane ID [--connection-generation N] ",
    "[--compose-project NAME [--compose-service NAME]] [--filter QUERY] ",
    "[--sort cpu|memory|memory-limit] [--output-file PATH]"
);
pub(crate) const RECORD_VERB: &str = "ssh-docker-usage-record";
pub(crate) const RECORD_HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-docker-usage-record --pane ID --seconds N --output-file PATH ",
    "[--connection-generation N] [--compose-project NAME [--compose-service NAME]] ",
    "[--filter QUERY] [--sort cpu|memory|memory-limit]"
);
pub(crate) const REPEAT_VERB: &str = "ssh-check-docker-usage-repeat";
pub(crate) const REPEAT_HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-check-docker-usage-repeat BASELINE --pane ID ",
    "[--connection-generation N] [--match-replacements-by-name] ",
    "[--max-cpu-increase-pp N] [--max-memory-increase-bytes N] ",
    "[--max-memory-limit-increase-pp N] --output-file ARCHIVE\n",
    "Provide at least one increase limit. Capture uses the baseline's scope and schedule."
);
pub(crate) const SUMMARY_VERB: &str = "summarize-docker-usage-recording";
pub(crate) const SUMMARY_HELP: &str =
    "w11term-cli summarize-docker-usage-recording RECORDING [--output-file PATH]";
pub(crate) const EXTRACT_VERB: &str = "extract-docker-usage-sample";
pub(crate) const EXTRACT_HELP: &str =
    "w11term-cli extract-docker-usage-sample RECORDING --at-seconds N [--output-file PATH]";
pub(crate) const EXTRACT_ARCHIVE_VERB: &str = "extract-docker-usage-recording";
pub(crate) const EXTRACT_ARCHIVE_HELP: &str =
    "w11term-cli extract-docker-usage-recording ARCHIVE --side before|after [--output-file PATH]";

pub(crate) fn parse_live(
    verb: &str,
    mut args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let (mut generation, mut output, mut sort, mut filter) = (None, None, None, None);
    let mut seconds = None;
    let mut scope = Scope::default();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .filter(|value| (flag == "--filter" || !value.is_empty()) && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        let duplicate = match flag.as_str() {
            "--pane" => pane
                .replace(
                    value
                        .parse()
                        .context("--pane requires a positive integer")?,
                )
                .is_some(),
            "--connection-generation" => generation
                .replace(
                    value
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                )
                .is_some(),
            "--compose-project" => scope.compose_project.replace(value).is_some(),
            "--compose-service" => scope.compose_service.replace(value).is_some(),
            "--filter" => filter.replace(value).is_some(),
            "--sort" => sort.replace(parse_sort(&value)?).is_some(),
            "--output-file" => output.replace(path::absolute(value)?).is_some(),
            "--seconds" if verb == RECORD_VERB => seconds
                .replace(value.parse().context("--seconds requires a whole number")?)
                .is_some(),
            _ => bail!("unknown option {flag} for {verb}"),
        };
        ensure!(!duplicate, "specify {flag} only once");
    }
    ensure!(
        scope.compose_service.is_none() || scope.compose_project.is_some(),
        "--compose-service requires --compose-project"
    );
    scope.filter = filter.unwrap_or_default();
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("Provide a positive --pane ID")?;
    let sort = sort.unwrap_or_default();
    if verb == RECORD_VERB {
        let seconds = seconds.context("Provide --seconds for the Docker usage recording")?;
        validate_record_duration(seconds)?;
        return Ok(Request::SshDockerUsageRecord {
            pane,
            connection_generation: generation,
            scope,
            sort,
            seconds,
            output_file: output.context("Provide --output-file for the Docker usage recording")?,
        });
    }
    Ok(Request::SshDockerUsageSnapshot {
        pane,
        connection_generation: generation,
        scope,
        sort,
        output_file: output,
    })
}

pub(crate) fn parse_peak_evidence(
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut args = args.peekable();
    let before = args
        .next_if(|value| !value.is_empty() && !value.starts_with("--"))
        .context("Provide Before and After Docker usage recordings or one comparison archive")?;
    let before = path::absolute(before)?;
    let after = if let Some(path) = args.next_if(|value| !value.starts_with("--")) {
        ensure!(!path.is_empty(), "Provide an After Docker usage recording");
        Some(path::absolute(path)?)
    } else {
        None
    };
    let (mut generation, mut before_id, mut after_id, mut output) = (None, None, None, None);
    let (mut source, mut budget) = (None, None);
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        let duplicate = match flag.as_str() {
            "--pane" => pane
                .replace(
                    value()?
                        .parse()
                        .context("--pane requires a positive integer")?,
                )
                .is_some(),
            "--connection-generation" => generation
                .replace(
                    value()?
                        .parse::<NonZeroU64>()
                        .context("--connection-generation requires a positive integer")?,
                )
                .is_some(),
            "--before-id" | "--after-id" => {
                let id = ContainerId::parse(value()?).with_context(|| {
                    format!("{flag} requires a full lowercase hexadecimal Docker container ID")
                })?;
                let slot = if flag == "--before-id" {
                    &mut before_id
                } else {
                    &mut after_id
                };
                slot.replace(id.full().to_owned()).is_some()
            }
            "--output-file" => output.replace(path::absolute(value()?)?).is_some(),
            "--logs" | "--events" => {
                ensure!(source.is_none(), "Choose exactly one of --logs or --events");
                source = Some(if flag == "--logs" {
                    DockerPeakEvidenceSource::Logs
                } else {
                    DockerPeakEvidenceSource::Events
                });
                continue;
            }
            _ => {
                let metric = budget_metric(&flag, false)
                    .with_context(|| format!("unknown option {flag} for {PEAK_EVIDENCE_VERB}"))?;
                ensure!(
                    budget.is_none(),
                    "Specify exactly one Docker peak increase budget"
                );
                budget = Some(parse_budget(false, metric, &flag, &value()?)?);
                continue;
            }
        };
        ensure!(!duplicate, "specify {flag} only once");
    }
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("Provide a positive --pane ID")?;
    let budget = budget.context("Specify exactly one Docker peak increase budget")?;
    Ok(Request::CompareSshDockerPeakEvidence(
        DockerPeakEvidenceRequest {
            pane,
            connection_generation: generation,
            before,
            after,
            before_id: before_id.context("Provide --before-id for the Docker peak comparison")?,
            after_id,
            metric: budget.metric,
            maximum: budget.maximum,
            source: source.context("Choose exactly one of --logs or --events")?,
            output_file: output.context("Provide --output-file for the Docker peak comparison")?,
        },
    ))
}

pub(crate) fn parse_repeat(
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut args = args.peekable();
    let baseline = args
        .next_if(|value| !value.is_empty() && !value.starts_with("--"))
        .context("Provide a baseline Docker usage recording")?;
    let baseline = path::absolute(baseline)?;
    let (mut generation, mut output) = (None, None);
    let mut match_replacements_by_name = false;
    let mut budgets = Vec::new();
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        let duplicate = match flag.as_str() {
            "--pane" => pane
                .replace(
                    value()?
                        .parse()
                        .context("--pane requires a positive integer")?,
                )
                .is_some(),
            "--connection-generation" => generation
                .replace(
                    value()?
                        .parse::<NonZeroU64>()
                        .context("--connection-generation requires a positive integer")?,
                )
                .is_some(),
            "--output-file" => output.replace(path::absolute(value()?)?).is_some(),
            "--match-replacements-by-name" => {
                std::mem::replace(&mut match_replacements_by_name, true)
            }
            _ => {
                let metric = budget_metric(&flag, false)
                    .with_context(|| format!("unknown option {flag} for {REPEAT_VERB}"))?;
                add_budget(&mut budgets, false, metric, &flag, &value()?)?;
                continue;
            }
        };
        ensure!(!duplicate, "specify {flag} only once");
    }
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("Provide a positive --pane ID")?;
    ensure!(
        !budgets.is_empty(),
        "Specify at least one Docker usage budget"
    );
    Ok(Request::SshCheckDockerUsageRepeat(
        DockerUsageRepeatRequest {
            pane,
            connection_generation: generation,
            baseline,
            budgets,
            match_replacements_by_name,
            output_file: output
                .context("Provide --output-file for the Docker repeat comparison archive")?,
        },
    ))
}

pub(crate) fn summarize(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, output, _) = recording_args(args, SUMMARY_VERB)?;
    let recording = Recording::open(path)?;
    offline::write_report(stdout, output, |file| recording.write_summary(file))
}

pub(crate) fn extract(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, output, offset) = recording_args(args, EXTRACT_VERB)?;
    let offset = offset.context("Provide the scheduled sample offset with --at-seconds")?;
    let snapshot = Recording::open(path)?.snapshot_at(offset)?;
    offline::write_report(stdout, output, |file| snapshot.write(file))
}

pub(crate) fn extract_archive(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [archive, flags @ ..] = args else {
        bail!("{EXTRACT_ARCHIVE_HELP}");
    };
    ensure!(
        !archive.is_empty() && !archive.starts_with("--"),
        "{EXTRACT_ARCHIVE_HELP}"
    );
    let options = read_capture_flags(EXTRACT_ARCHIVE_VERB, flags.iter().cloned(), |flag| {
        matches!(flag, "--side" | "--output-file")
    })?
    .flags;
    let side = match options.get("--side").map(String::as_str) {
        Some("before") => 0,
        Some("after") => 1,
        _ => bail!("--side requires before or after"),
    };
    let output = options.get("--output-file").map(String::as_str);
    ensure!(
        output.is_none_or(|path| !path.is_empty() && !path.starts_with("--")),
        "--output-file requires a path"
    );
    let (_, recordings, _) = RecordingArchive::open(Path::new(archive))?.into_parts();
    offline::write_report(stdout, output, |file| recordings[side].write(file))
}

fn recording_args<'a>(
    args: &'a [String],
    verb: &str,
) -> Result<(&'a Path, Option<&'a str>, Option<u64>)> {
    let (path, rest) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide a Docker usage recording")?;
    let mut flags = rest.iter().peekable();
    let (mut output, mut offset) = (None, None);
    while let Some(flag) = flags.next() {
        let value = flags
            .next_if(|value| !value.is_empty() && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        let duplicate = match flag.as_str() {
            "--output-file" => output.replace(value.as_str()).is_some(),
            "--at-seconds" if verb == EXTRACT_VERB => offset
                .replace(
                    value
                        .parse()
                        .context("--at-seconds requires a nonnegative integer")?,
                )
                .is_some(),
            _ => bail!("unknown option {flag} for {verb}"),
        };
        ensure!(!duplicate, "specify {flag} only once");
    }
    Ok((Path::new(path), output, offset))
}

fn parse_sort(value: &str) -> Result<Sort> {
    match value {
        "cpu" => Ok(Sort::Cpu),
        "memory" => Ok(Sort::Memory),
        "memory-limit" => Ok(Sort::MemoryLimit),
        _ => bail!("--sort requires cpu, memory, or memory-limit"),
    }
}

fn input_paths(args: &[String]) -> Result<(&str, Option<&str>, &[String])> {
    let [first, rest @ ..] = args else {
        bail!("Provide two Docker usage snapshots or one comparison archive");
    };
    ensure!(
        !first.is_empty() && !first.starts_with("--"),
        "Provide two Docker usage snapshots or one comparison archive"
    );
    let (after, flags) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => {
            ensure!(!after.is_empty(), "Provide an After Docker usage snapshot");
            (Some(after.as_str()), flags)
        }
        _ => (None, rest),
    };
    Ok((first, after, flags))
}

pub(crate) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (first, after, flags) = input_paths(args)?;
    let mut sort = None;
    let mut filter = None;
    let mut output = None;
    let mut changes_only = None;
    let mut archive = false;
    let mut flags = flags.iter().peekable();
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--sort" => &mut sort,
            "--filter" => &mut filter,
            "--output-file" => &mut output,
            "--changes-only" | "--all" => {
                ensure!(
                    changes_only.is_none(),
                    "specify only one of --changes-only or --all"
                );
                changes_only = Some(flag == "--changes-only");
                continue;
            }
            "--archive" => {
                ensure!(!archive, "specify {flag} only once");
                archive = true;
                continue;
            }
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next_if(|value| {
                    (flag == "--filter" || !value.is_empty()) && !value.starts_with("--")
                })
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let sort = sort.map(parse_sort).transpose()?;
    let Pair {
        reports: [before, after],
        paths,
        view,
    } = Pair::open(first, after)?;
    let paths = paths.each_ref().map(PathBuf::as_path);
    let selection = Selection {
        query: filter.unwrap_or(&view.query),
        sort: sort.unwrap_or(view.sort),
        changes_only: changes_only.unwrap_or(view.changes_only),
    };
    offline::write_report(stdout, output, |file| {
        if archive {
            before.write_comparison_archive(&after, paths, selection, file)
        } else {
            before.write_comparison_markdown(&after, paths, selection, file)
        }
    })
}

pub(crate) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (first, after, flags) = input_paths(args)?;
    let options = budget_options(flags, CHECK_VERB)?;
    let Pair {
        reports: [before, after],
        paths,
        view,
    } = Pair::open(first, after)?;
    let report = before.check_increases(
        &after,
        paths.each_ref().map(PathBuf::as_path),
        options.filter.unwrap_or(&view.query),
        &options.budgets,
    )?;
    offline::write_report(stdout, options.output, |file| report.write(file))?;
    Ok(check_exit_code(report.outcome))
}

pub(crate) fn check_recording(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (path, flags) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide a Docker usage recording")?;
    let options = budget_options(flags, CHECK_RECORDING_VERB)?;
    let path = Path::new(path);
    let recording = Recording::open(path)?;
    let report =
        recording.check_peaks(path, options.filter.unwrap_or_default(), &options.budgets)?;
    offline::write_report(stdout, options.output, |file| report.write(file))?;
    Ok(check_exit_code(report.outcome))
}

pub(crate) fn compare_recordings(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    recording_pair(args, stdout, COMPARE_RECORDINGS_VERB).map(|_| ())
}

pub(crate) fn check_recordings(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    recording_pair(args, stdout, CHECK_RECORDINGS_VERB)
}

fn recording_pair(args: &[String], stdout: &mut dyn Write, verb: &str) -> Result<ExitCode> {
    let checking = verb == CHECK_RECORDINGS_VERB;
    let [first, rest @ ..] = args else {
        bail!("Provide Before and After Docker usage recordings or an archive");
    };
    ensure!(
        !first.is_empty() && !first.starts_with("--"),
        "Provide Before and After Docker usage recordings or an archive"
    );
    let (after, rest) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => {
            ensure!(!after.is_empty(), "Provide an After Docker usage recording");
            (Some(after), flags)
        }
        _ => (None, rest),
    };
    let (mut sort, mut filter, mut output) = (None, None, None);
    let mut match_names = None;
    let mut archive = false;
    let mut budgets = Vec::new();
    let mut flags = rest.iter().peekable();
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next_if(|value| {
                    (flag == "--filter" || !value.is_empty()) && !value.starts_with("--")
                })
                .map(String::as_str)
                .with_context(|| format!("{flag} requires a value"))
        };
        let target = match flag.as_str() {
            "--sort" => &mut sort,
            "--filter" => &mut filter,
            "--output-file" => &mut output,
            "--match-replacements-by-name" | "--match-by-id" => {
                ensure!(
                    match_names.is_none(),
                    "specify only one of --match-replacements-by-name or --match-by-id"
                );
                match_names = Some(flag == "--match-replacements-by-name");
                continue;
            }
            "--archive" if !checking => {
                ensure!(!archive, "specify {flag} only once");
                archive = true;
                continue;
            }
            _ if checking => {
                let metric = budget_metric(flag, false)
                    .with_context(|| format!("unknown option {flag} for {verb}"))?;
                add_budget(&mut budgets, false, metric, flag, value()?)?;
                continue;
            }
            _ => bail!("unknown option {flag} for {verb}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(value()?);
    }
    ensure!(
        !checking || after.is_none() || !budgets.is_empty(),
        "Specify at least one Docker usage budget"
    );
    let (paths, [before, after], view, saved_budgets) = if let Some(after) = after {
        let paths = [PathBuf::from(first), PathBuf::from(after)];
        let before =
            Recording::open(&paths[0]).context("Opening the Before Docker usage recording")?;
        let after =
            Recording::open(&paths[1]).context("Opening the After Docker usage recording")?;
        (
            paths,
            [before, after],
            RecordingArchiveView::default(),
            Vec::new(),
        )
    } else {
        let archive = RecordingArchive::open(Path::new(first))
            .context("Opening the Docker recording comparison archive")?;
        let saved_budgets = archive
            .gate()
            .map_or_else(Vec::new, |gate| gate.budgets.clone());
        let (paths, recordings, view) = archive.into_parts();
        (paths, recordings, view, saved_budgets)
    };
    let options = RecordingComparisonOptions {
        filter: filter.unwrap_or(&view.query),
        sort: sort.map(parse_sort).transpose()?.unwrap_or(view.sort),
        match_replacements_by_name: match_names.unwrap_or(view.match_replacements_by_name),
    };
    let paths = paths.each_ref().map(PathBuf::as_path);
    if archive {
        if saved_budgets.is_empty() {
            offline::write_report(stdout, output, |file| {
                before.write_comparison_archive(&after, paths, options, file)
            })?;
        } else {
            let checked =
                before.checked_comparison_archive(&after, paths, options, &saved_budgets)?;
            offline::write_report(stdout, output, |file| checked.write(file))?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let comparison = before.compare_peaks(&after, paths, options)?;
    if checking {
        let limits = if budgets.is_empty() {
            &saved_budgets
        } else {
            &budgets
        };
        let report = comparison.check_increases(limits)?;
        offline::write_report(stdout, output, |file| report.write(file))?;
        return Ok(check_exit_code(report.outcome));
    }
    offline::write_report(stdout, output, |file| comparison.write(file))?;
    Ok(ExitCode::SUCCESS)
}

struct BudgetOptions<'a> {
    budgets: Vec<Budget>,
    filter: Option<&'a str>,
    output: Option<&'a str>,
}

fn budget_options<'a>(flags: &'a [String], verb: &str) -> Result<BudgetOptions<'a>> {
    let absolute = verb == CHECK_RECORDING_VERB;
    let mut budgets: Vec<Budget> = Vec::new();
    let (mut filter, mut output) = (None, None);
    let mut flags = flags.iter().peekable();
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next_if(|value| {
                    (flag == "--filter" || !value.is_empty()) && !value.starts_with("--")
                })
                .map(String::as_str)
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--filter" => {
                ensure!(filter.is_none(), "specify {flag} only once");
                filter = Some(value()?);
            }
            "--output-file" => {
                ensure!(output.is_none(), "specify {flag} only once");
                output = Some(value()?);
            }
            _ => {
                let metric = budget_metric(flag, absolute)
                    .with_context(|| format!("unknown option {flag} for {verb}"))?;
                add_budget(&mut budgets, absolute, metric, flag, value()?)?;
            }
        }
    }
    ensure!(
        !budgets.is_empty(),
        "Specify at least one Docker usage budget"
    );
    Ok(BudgetOptions {
        budgets,
        filter,
        output,
    })
}

fn budget_metric(flag: &str, absolute: bool) -> Option<Sort> {
    match (absolute, flag) {
        (false, "--max-cpu-increase-pp") | (true, "--max-cpu-percent") => Some(Sort::Cpu),
        (false, "--max-memory-increase-bytes") | (true, "--max-memory-bytes") => Some(Sort::Memory),
        (false, "--max-memory-limit-increase-pp") | (true, "--max-memory-limit-percent") => {
            Some(Sort::MemoryLimit)
        }
        _ => None,
    }
}

fn add_budget(
    budgets: &mut Vec<Budget>,
    absolute: bool,
    metric: Sort,
    flag: &str,
    value: &str,
) -> Result<()> {
    ensure!(
        budgets.iter().all(|budget| budget.metric != metric),
        "specify {flag} only once"
    );
    budgets.push(parse_budget(absolute, metric, flag, value)?);
    Ok(())
}

fn parse_budget(absolute: bool, metric: Sort, flag: &str, value: &str) -> Result<Budget> {
    Budget::parse(metric, value).with_context(|| match metric {
        Sort::Memory => format!("{flag} requires a nonnegative integer in bytes"),
        _ if absolute => {
            format!("{flag} requires a nonnegative percentage with up to two decimal places")
        }
        _ => format!("{flag} requires nonnegative percentage points with up to two decimal places"),
    })
}

struct Pair {
    reports: [Report; 2],
    paths: [PathBuf; 2],
    view: ArchiveView,
}

impl Pair {
    fn open(first: &str, after: Option<&str>) -> Result<Self> {
        if let Some(after) = after {
            let paths: [PathBuf; 2] = [first.into(), after.into()];
            let before =
                Report::open(&paths[0]).context("Opening the Before Docker usage snapshot")?;
            let after =
                Report::open(&paths[1]).context("Opening the After Docker usage snapshot")?;
            return Ok(Self {
                reports: [before, after],
                paths,
                view: ArchiveView {
                    sort: Sort::Cpu,
                    query: String::new(),
                    changes_only: false,
                },
            });
        }
        let archive = Archive::open(Path::new(first))
            .context("Opening the Docker usage comparison archive")?;
        Ok(Self {
            reports: [archive.before.report, archive.after.report],
            paths: [archive.before.name.into(), archive.after.name.into()],
            view: archive.view,
        })
    }
}
