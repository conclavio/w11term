use super::{health::check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use w11term::{
    ssh::TriageReport,
    triage_comparison::{Budget, Comparison, Filter, Scope},
};

pub(super) const COMPARE_VERB: &str = "compare-linux-triage";
pub(super) const COMPARE_HELP: &str = "w11term-cli compare-linux-triage BEFORE AFTER [--scope summary|disks|interfaces|cpus|processes] [--query TEXT] [--changes-only] [--format json|text] [--output-file PATH]";
pub(super) const CHECK_VERB: &str = "check-linux-triage";
pub(super) const SAVE_SETTINGS_VERB: &str = "save-linux-triage-budget-settings";
macro_rules! budget_help {
    ($usage:literal, $details:literal) => {
        concat!(
            $usage,
            "\n",
            "[--max-cpu-busy-increase-pp N] [--max-available-memory-drop-mib N]\n",
            "[--max-process-cpu-increase-pp UID:COMMAND=N]\n",
            "[--max-logical-cpu-busy-increase-pp CPU=N] [--max-logical-cpu-io-wait-increase-pp CPU=N]\n",
            "[--max-logical-cpu-steal-increase-pp CPU=N]\n",
            "[--max-device-busy-increase-pp [DEVICE=]N] [--max-io-latency-increase-ms [DEVICE=]N]\n",
            "[--max-interface-receive-increase-kib-per-second INTERFACE=N]\n",
            "[--max-interface-transmit-increase-kib-per-second INTERFACE=N]\n",
            "[--max-interface-traffic-increase-kib-per-second INTERFACE=N]\n",
            "[--max-tcp-retransmits-increase-per-second N]\n",
            $details,
        )
    };
}
pub(super) const CHECK_HELP: &str = budget_help!(
    "w11term-cli check-linux-triage BEFORE AFTER [--settings-file PATH] [--output-file PATH]",
    "Supply a settings file or at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const SAVE_SETTINGS_HELP: &str = budget_help!(
    "w11term-cli save-linux-triage-budget-settings [--output-file PATH]",
    "Set at least one inclusive limit. Omit --output-file to write the settings JSON to stdout."
);

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut args = args.iter();
    let before = args.next().context("provide the BEFORE triage report")?;
    let after = args.next().context("provide the AFTER triage report")?;
    let mut format = None;
    let mut scope = None;
    let mut query = None;
    let mut changes_only = false;
    let mut output_file = None;
    while let Some(flag) = args.next() {
        if flag == "--changes-only" {
            ensure!(!changes_only, "specify {flag} only once");
            changes_only = true;
            continue;
        }
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--scope" => &mut scope,
            "--query" => &mut query,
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
    let scope = match scope {
        None | Some("summary") => Scope::Summary,
        Some("disks") => Scope::Disks,
        Some("interfaces") => Scope::Interfaces,
        Some("cpus") => Scope::Cpus,
        Some("processes") => Scope::Processes,
        Some(_) => bail!("--scope requires summary, disks, interfaces, cpus, or processes"),
    };
    let mut comparison = load_comparison(before, after)?;
    if scope != comparison.scope() {
        comparison = comparison.with_scope(scope);
    }
    let filter = Filter {
        query: query.unwrap_or_default().to_owned(),
        changes_only,
    };
    offline::write_report(stdout, output_file, |dest| {
        if text {
            comparison.write_filtered_report(&filter, dest)
        } else {
            comparison.write_filtered_json(&filter, dest)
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
    let options = BudgetOptions::parse(options)?;
    let budgets = if let Some(file) = options.settings_file {
        ensure!(
            options.budgets.is_empty(),
            "Use --settings-file in place of the triage limit flags"
        );
        Budget::load_settings(Path::new(file))?
    } else {
        Budget::validate_limits(&options.budgets)?;
        options.budgets
    };
    let comparison = load_comparison(before, after)?;
    let report = comparison.check(&budgets);
    offline::write_report(stdout, options.output_file, |dest| report.write(dest))?;
    Ok(check_exit_code(report.outcome))
}

pub(super) fn save_settings(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let options = BudgetOptions::parse(args)?;
    ensure!(
        options.settings_file.is_none(),
        "Supply limit flags when saving triage budget settings"
    );
    let settings = Budget::settings_json(&options.budgets)?;
    offline::write_report(stdout, options.output_file, |dest| {
        dest.write_all(settings.as_bytes())
    })
}

#[derive(Default)]
struct BudgetOptions<'a> {
    budgets: Vec<Budget>,
    settings_file: Option<&'a str>,
    output_file: Option<&'a str>,
}

impl<'a> BudgetOptions<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let mut options = args.iter().map(String::as_str);
        let mut parsed = Self::default();
        while let Some(flag) = options.next() {
            let value = options
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?;
            let target = match flag {
                "--settings-file" => &mut parsed.settings_file,
                "--output-file" => &mut parsed.output_file,
                _ => {
                    parsed.budgets.push(Budget::from_flag(flag, value)?);
                    continue;
                }
            };
            ensure!(target.replace(value).is_none(), "Specify {flag} only once");
        }
        Ok(parsed)
    }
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
