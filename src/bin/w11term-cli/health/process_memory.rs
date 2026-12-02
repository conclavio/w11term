use super::{check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode};
use w11term::ssh::health::process_memory::comparison::{
    Comparison,
    budget::{Budget, Metric},
};

pub(crate) const VERB: &str = "compare-ssh-process-memory";
pub(crate) const HELP: &str = "w11term-cli compare-ssh-process-memory BEFORE AFTER [--format json|markdown] [--changes-only] [--output-file PATH]";
pub(crate) const CHECK_VERB: &str = "check-ssh-process-memory";
pub(crate) const CHECK_HELP: &str = concat!(
    "w11term-cli check-ssh-process-memory BEFORE AFTER [--max-rss-increase-bytes N] ",
    "[--max-pss-increase-bytes N] [--max-cgroup-memory-increase-bytes N] ",
    "[--max-cgroup-swap-increase-bytes N] [--max-cgroup-full-increase-pp N] [--output-file PATH]\n",
    "Specify at least one limit. The cgroup pressure limit applies to the 10-second full stall average.\n",
    "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);

fn inputs(args: &[String]) -> Result<([&Path; 2], &[String])> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide Before and After SSH process memory reports");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide Before and After SSH process memory reports"
    );
    Ok(([Path::new(before), Path::new(after)], flags))
}

pub(crate) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (paths, flags) = inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    let mut changes_only = false;
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--changes-only" => {
                ensure!(!changes_only, "specify {flag} only once");
                changes_only = true;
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
    let comparison = Comparison::open(paths)?;
    offline::write_report(stdout, output_file, |output| {
        if markdown {
            comparison.write_markdown(paths, output, changes_only)
        } else {
            comparison.write_json(paths, output, changes_only)
        }
    })
}

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (paths, flags) = inputs(args)?;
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
    let comparison = Comparison::open(paths)?;
    let report = comparison.check(paths, &budgets)?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}
