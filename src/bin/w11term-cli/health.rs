use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode};
use w11term::ssh::health::saved::{Archive, Budget, Document, Metric, Outcome, history};

pub(super) const COMPARE_VERB: &str = "compare-ssh-health";
pub(super) const COMPARE_HELP: &str = "w11term-cli compare-ssh-health (BEFORE AFTER | COMPARISON) [--format markdown|json] [--changes-only] [--output-file PATH]";
pub(super) const COMPARE_HISTORY_VERB: &str = "compare-ssh-health-history";
pub(super) const COMPARE_HISTORY_HELP: &str =
    "w11term-cli compare-ssh-health-history BEFORE AFTER [--changes-only] [--output-file PATH]";
pub(super) const CHECK_VERB: &str = "check-ssh-health";
pub(super) const CHECK_HELP: &str = "w11term-cli check-ssh-health (BEFORE AFTER | COMPARISON) [--max-cpu-increase-pp N] [--max-memory-drop-mib N] [--max-io-full-increase-pp N] [--output-file PATH]\nSpecify at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error.";

struct Inputs<'a> {
    before: &'a Path,
    after: Option<&'a Path>,
}

fn inputs(args: &[String]) -> Result<(Inputs<'_>, &[String])> {
    let (first, rest) = args
        .split_first()
        .filter(|(first, _)| !first.starts_with("--") && !first.is_empty())
        .context("Provide two SSH Health snapshots or a saved comparison")?;
    let (after, rest) = match rest {
        [second, flags @ ..] if !second.starts_with("--") => (Some(Path::new(second)), flags),
        _ => (None, rest),
    };
    Ok((
        Inputs {
            before: Path::new(first),
            after,
        },
        rest,
    ))
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let mut args = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    let mut changes_only = false;
    while let Some(flag) = args.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--changes-only" => {
                ensure!(!changes_only, "specify --changes-only only once");
                changes_only = true;
                continue;
            }
            _ => bail!("unknown option {flag} for {COMPARE_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            args.next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let markdown = match format {
        None | Some("markdown") => true,
        Some("json") => false,
        Some(_) => bail!("--format requires markdown or json"),
    };
    ensure!(
        markdown || !changes_only,
        "--changes-only requires Markdown output"
    );
    let comparison = if let Some(after) = after {
        Document::compare(before, after)?
    } else {
        Document::open_archive(before)?
    };
    if markdown {
        offline::write_report(stdout, output_file, |dest| {
            comparison.write_comparison_markdown(dest, changes_only)
        })
    } else {
        let archive = comparison
            .archive
            .as_ref()
            .context("An SSH Health comparison is required")?;
        offline::write_report(stdout, output_file, |dest| archive.write(dest))
    }
}

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut budgets = Vec::<Budget>::new();
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        let metric = match flag.as_str() {
            "--max-cpu-increase-pp" => Metric::CpuIncrease,
            "--max-memory-drop-mib" => Metric::AvailableMemoryDrop,
            "--max-io-full-increase-pp" => Metric::IoFull10sIncrease,
            "--output-file" => {
                ensure!(output_file.is_none(), "specify {flag} only once");
                output_file = Some(value()?.as_str());
                continue;
            }
            _ => bail!("unknown option {flag} for {CHECK_VERB}"),
        };
        ensure!(
            budgets.iter().all(|budget| budget.metric != metric),
            "specify {flag} only once"
        );
        let value = value()?;
        let maximum = if metric == Metric::AvailableMemoryDrop {
            value
                .parse::<u64>()
                .ok()
                .and_then(|mib| mib.checked_mul(1024 * 1024))
                .context(
                    "--max-memory-drop-mib requires a nonnegative integer that fits in bytes",
                )?
        } else {
            u64::from(offline::parse_percentage_points(flag, value)?)
        };
        budgets.push(Budget { metric, maximum });
    }
    ensure!(
        !budgets.is_empty(),
        "Specify at least one SSH Health budget"
    );
    let archive = match after {
        Some(after) => Archive::from_files(before, after)?,
        None => Archive::open(before)?,
    };
    let report = archive.check(&budgets)?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(match report.outcome {
        Outcome::Passed => ExitCode::SUCCESS,
        Outcome::Exceeded => ExitCode::from(2),
        Outcome::Inconclusive => ExitCode::FAILURE,
    })
}

pub(super) fn compare_histories(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide Before and After SSH Health history files");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide Before and After SSH Health history files"
    );
    let mut flags = flags.iter().peekable();
    let mut changes_only = false;
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--changes-only" => {
                ensure!(!changes_only, "specify --changes-only only once");
                changes_only = true;
            }
            "--output-file" => {
                ensure!(output_file.is_none(), "specify --output-file only once");
                output_file = Some(
                    flags
                        .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                        .context("--output-file requires a path")?
                        .as_str(),
                );
            }
            _ => bail!("unknown option {flag} for {COMPARE_HISTORY_VERB}"),
        }
    }
    let comparison = history::Comparison::open(Path::new(before), Path::new(after))?;
    offline::write_report(stdout, output_file, |output| {
        comparison.write(output, changes_only)
    })
}
