use super::{health::check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::PathBuf, process::ExitCode, sync::Arc};
use w11term::{
    ssh::TriageReport,
    triage_comparison::{Budget, BudgetMetric, Comparison},
};

pub(super) const COMPARE_VERB: &str = "compare-linux-triage";
pub(super) const COMPARE_HELP: &str =
    "w11term-cli compare-linux-triage BEFORE AFTER [--format json|text] [--output-file PATH]";
pub(super) const CHECK_VERB: &str = "check-linux-triage";
pub(super) const CHECK_HELP: &str = concat!(
    "w11term-cli check-linux-triage BEFORE AFTER [--output-file PATH]\n",
    "[--max-cpu-busy-increase-pp N] [--max-available-memory-drop-mib N]\n",
    "[--max-device-busy-increase-pp N] [--max-io-latency-increase-ms N]\n",
    "[--max-tcp-retransmits-increase-per-second N]\n",
    "Set at least one inclusive limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error.",
);

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut args = args.iter();
    let before = args.next().context("provide the BEFORE triage report")?;
    let after = args.next().context("provide the AFTER triage report")?;
    let mut format = None;
    let mut output_file = None;
    while let Some(flag) = args.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {COMPARE_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            args.next()
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let text = match format {
        None | Some("json") => false,
        Some("text") => true,
        Some(_) => bail!("--format requires json or text"),
    };
    let comparison = load_comparison(before, after)?;
    offline::write_report(stdout, output_file, |dest| {
        if text {
            comparison.write_report(dest)
        } else {
            comparison.write_json(dest)
        }
    })
}

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [before, after, options @ ..] = args else {
        bail!("Provide the Before and After triage reports");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide the Before and After triage reports"
    );
    let mut options = options.iter().map(String::as_str);
    let mut budgets: Vec<Budget> = Vec::new();
    let mut output_file = None;
    while let Some(flag) = options.next() {
        let value = options
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        let (metric, percentage) = match flag {
            "--max-cpu-busy-increase-pp" => (BudgetMetric::CpuBusy, true),
            "--max-available-memory-drop-mib" => (BudgetMetric::AvailableMemory, false),
            "--max-device-busy-increase-pp" => (BudgetMetric::DeviceBusy, true),
            "--max-io-latency-increase-ms" => (BudgetMetric::IoLatency, false),
            "--max-tcp-retransmits-increase-per-second" => (BudgetMetric::TcpRetransmits, false),
            "--output-file" => {
                ensure!(
                    output_file.replace(value).is_none(),
                    "Specify {flag} only once"
                );
                continue;
            }
            _ => bail!("Unknown option {flag} for {CHECK_VERB}"),
        };
        ensure!(
            budgets.iter().all(|budget| budget.metric != metric),
            "Specify {flag} only once"
        );
        let maximum_hundredths = if percentage {
            u64::from(offline::parse_percentage_points(flag, value)?)
        } else {
            parse_hundredths(value).with_context(|| format!(
                "{flag} requires a nonnegative decimal with up to two decimal places in the supported range"
            ))?
        };
        budgets.push(Budget {
            metric,
            maximum_hundredths,
        });
    }
    ensure!(
        !budgets.is_empty(),
        "Specify at least one triage comparison limit"
    );
    let comparison = load_comparison(before, after)?;
    let report = comparison.check(&budgets);
    offline::write_report(stdout, output_file, |dest| report.write(dest))?;
    Ok(check_exit_code(report.outcome))
}

fn parse_hundredths(text: &str) -> Option<u64> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if (1..=2).contains(&fraction.len()) => (whole, Some(fraction)),
        Some(_) => return None,
        None => (text, None),
    };
    if !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let amount = whole.parse::<u64>().ok()?.checked_mul(100)?;
    let amount = match fraction {
        Some(fraction) if fraction.bytes().all(|byte| byte.is_ascii_digit()) => amount
            .checked_add(
                fraction.parse::<u64>().ok()? * if fraction.len() == 1 { 10 } else { 1 },
            )?,
        Some(_) => return None,
        None => amount,
    };
    (amount < (1_u64 << 53)).then_some(amount)
}

fn load_comparison(before: &str, after: &str) -> Result<Comparison> {
    let paths = [PathBuf::from(before), PathBuf::from(after)];
    let load = |side: usize, label: &str| {
        TriageReport::load(&paths[side])
            .with_context(|| {
                format!(
                    "Reading the {label} triage report {}",
                    paths[side].display()
                )
            })
            .map(Arc::new)
    };
    let reports = [load(0, "before")?, load(1, "after")?];
    Ok(Comparison::new(reports, paths.map(Some)))
}
