use super::{check_exit_code, history, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode};
use w11term::ssh::health::{
    HISTORY_SLOTS,
    process_io::{
        StorageDirection,
        history::{Archive, Report, budget::BudgetReport},
    },
};

pub(crate) const VERB: &str = "check-ssh-process-storage-history";
pub(crate) const HELP: &str = concat!(
    "w11term-cli check-ssh-process-storage-history (BEFORE AFTER | ARCHIVE) ",
    "[--max-read-peak-increase-bps N] [--max-write-peak-increase-bps N] ",
    "[--min-samples N] [--output-file PATH]\n",
    "Specify at least one limit in bytes per second. Exit 0 passes, exit 2 exceeds a limit, ",
    "and exit 1 is inconclusive or an error."
);

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [first, rest @ ..] = args else {
        bail!("Provide two process storage I/O histories or a comparison archive");
    };
    let (after, flags) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => (Some(after), flags),
        _ => (None, rest),
    };
    ensure!(
        !first.is_empty() && !first.starts_with("--") && after.is_none_or(|path| !path.is_empty()),
        "Provide two process storage I/O histories or a comparison archive"
    );
    let mut flags = flags.iter();
    let (mut read, mut write, mut min_samples, mut output_file) = (None, None, None, None);
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--max-read-peak-increase-bps" => &mut read,
            "--max-write-peak-increase-bps" => &mut write,
            "--min-samples" => &mut min_samples,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    ensure!(
        read.is_some() || write.is_some(),
        "Specify at least one peak increase limit"
    );
    let budgets = [
        (StorageDirection::Read, "--max-read-peak-increase-bps", read),
        (
            StorageDirection::Write,
            "--max-write-peak-increase-bps",
            write,
        ),
    ]
    .into_iter()
    .filter_map(|(direction, flag, raw)| raw.map(|raw| (direction, flag, raw)))
    .map(|(direction, flag, raw)| {
        raw.parse::<u64>()
            .map(|limit| (direction, limit))
            .with_context(|| format!("{flag} requires a nonnegative integer"))
    })
    .collect::<Result<Vec<_>>>()?;
    let min_samples = min_samples.map_or(Ok(history::DEFAULT_MIN_SAMPLES), |raw| {
        raw.parse::<usize>()
            .ok()
            .filter(|count| (1..=HISTORY_SLOTS).contains(count))
            .with_context(|| format!("--min-samples requires a count from 1 to {HISTORY_SLOTS}"))
    })?;
    let [before, after] = if let Some(after) = after {
        [
            Report::open(Path::new(first))
                .context("Opening the Before process storage I/O history")?,
            Report::open(Path::new(after))
                .context("Opening the After process storage I/O history")?,
        ]
    } else {
        let archive = Archive::open(Path::new(first))
            .context("Opening the process storage comparison archive")?;
        [archive.before.history, archive.after.history]
    };
    let report = BudgetReport::new([&before, &after], &budgets, min_samples)?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}
