use super::{check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode};
use w11term::ssh::health::process_memory::{
    comparison::{
        Comparison,
        budget::{Budget, Metric},
    },
    history::{History, comparison::Comparison as HistoryComparison},
};

pub(crate) const VERB: &str = "compare-ssh-process-memory";
pub(crate) const HELP: &str = "w11term-cli compare-ssh-process-memory (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only | --archive] [--output-file PATH]";
pub(crate) const CHECK_VERB: &str = "check-ssh-process-memory";
pub(crate) const SUMMARY_VERB: &str = "summarize-ssh-process-memory-history";
pub(crate) const SUMMARY_HELP: &str = "w11term-cli summarize-ssh-process-memory-history FILE [--format json|markdown] [--output-file PATH]";
pub(crate) const HISTORY_COMPARE_VERB: &str = "compare-ssh-process-memory-histories";
pub(crate) const HISTORY_COMPARE_HELP: &str = "w11term-cli compare-ssh-process-memory-histories BEFORE AFTER [--format json|markdown] [--output-file PATH]";
pub(crate) const CHECK_HELP: &str = concat!(
    "w11term-cli check-ssh-process-memory (BEFORE AFTER | ARCHIVE) [--max-rss-increase-bytes N] ",
    "[--max-pss-increase-bytes N] [--max-cgroup-memory-increase-bytes N] ",
    "[--max-cgroup-swap-increase-bytes N] [--max-cgroup-full-increase-pp N] [--output-file PATH]\n",
    "Specify at least one limit. The cgroup pressure limit applies to the 10-second full stall average.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);

enum Input<'a> {
    Files([&'a Path; 2]),
    Archive(&'a Path),
}

impl Input<'_> {
    fn open(self) -> Result<Comparison> {
        match self {
            Self::Files(paths) => Comparison::open(paths),
            Self::Archive(path) => Comparison::open_archive(path),
        }
    }
}

fn inputs(args: &[String]) -> Result<(Input<'_>, &[String])> {
    let (before, rest) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide Before and After SSH process memory reports or a comparison archive")?;
    match rest {
        [after, flags @ ..] if !after.starts_with("--") => {
            ensure!(
                !after.is_empty(),
                "Provide an After SSH process memory report"
            );
            Ok((Input::Files([Path::new(before), Path::new(after)]), flags))
        }
        _ => Ok((Input::Archive(Path::new(before)), rest)),
    }
}

pub(crate) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, flags) = inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    let mut changes_only = false;
    let mut archive = false;
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--changes-only" => {
                ensure!(!changes_only, "specify {flag} only once");
                changes_only = true;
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
                .next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        Some(_) => bail!("--format requires json or markdown"),
    };
    ensure!(
        !archive || !changes_only,
        "Choose --archive or --changes-only"
    );
    ensure!(!archive || !markdown, "--archive requires JSON output");
    let comparison = input.open()?;
    offline::write_report(stdout, output_file, |output| {
        if archive {
            comparison.archive().write(output)
        } else if markdown {
            comparison.write_markdown(output, changes_only)
        } else {
            comparison.write_json(output, changes_only)
        }
    })
}

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, flags) = inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut budgets = Vec::<Budget>::new();
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let metric = match flag.as_str() {
            "--max-rss-increase-bytes" => Some(Metric::Rss),
            "--max-pss-increase-bytes" => Some(Metric::Pss),
            "--max-cgroup-memory-increase-bytes" => Some(Metric::CgroupMemory),
            "--max-cgroup-swap-increase-bytes" => Some(Metric::CgroupSwap),
            "--max-cgroup-full-increase-pp" => Some(Metric::CgroupFullPressure),
            "--output-file" => None,
            _ => bail!("unknown option {flag} for {CHECK_VERB}"),
        };
        let value = flags
            .next_if(|value| !value.is_empty() && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        let Some(metric) = metric else {
            ensure!(output_file.is_none(), "specify {flag} only once");
            output_file = Some(value.as_str());
            continue;
        };
        ensure!(
            budgets.iter().all(|budget| budget.metric != metric),
            "specify {flag} only once"
        );
        let maximum = if metric == Metric::CgroupFullPressure {
            u64::from(offline::parse_percentage_points(flag, value)?)
        } else {
            value
                .parse::<u64>()
                .with_context(|| format!("{flag} requires a nonnegative integer byte count"))?
        };
        budgets.push(Budget { metric, maximum });
    }
    ensure!(
        !budgets.is_empty(),
        "Specify at least one process memory increase limit"
    );
    let comparison = input.open()?;
    let report = comparison.check(&budgets)?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}

pub(crate) fn summarize_history(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, flags) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide a saved SSH process memory history")?;
    let (markdown, output_file) = history_output(flags, SUMMARY_VERB)?;
    let history = History::open(Path::new(path))?;
    offline::write_report(stdout, output_file, |output| {
        if markdown {
            history.write_summary_markdown(output)
        } else {
            history.write_summary_json(output)
        }
    })
}

pub(crate) fn compare_histories(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide Before and After SSH process memory histories");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide Before and After SSH process memory histories"
    );
    let (markdown, output_file) = history_output(flags, HISTORY_COMPARE_VERB)?;
    let comparison = HistoryComparison::open([before, after].map(Path::new))?;
    offline::write_report(stdout, output_file, |output| {
        if markdown {
            comparison.write_markdown(output)
        } else {
            comparison.write_json(output)
        }
    })
}

fn history_output<'a>(flags: &'a [String], verb: &str) -> Result<(bool, Option<&'a str>)> {
    let mut flags = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {verb}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        Some(_) => bail!("--format requires json or markdown"),
    };
    Ok((markdown, output_file))
}
