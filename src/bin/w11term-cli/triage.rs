use super::{health::check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    path::{self, Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use w11term::{
    control::{LinuxTriageTarget, Request, validate_linux_triage_targets},
    ssh::TriageReport,
    triage_comparison::{Budget, Comparison, Filter, Scope},
};

pub(super) const MANY_VERB: &str = "linux-triage-many";
pub(super) const MANY_HELP: &str = concat!(
    "w11term-cli [--pid PID] linux-triage-many --target PANE:GENERATION --target PANE:GENERATION ",
    "[--target PANE:GENERATION ...] --output-directory NEW_PATH\n",
    "Supply two to four distinct SSH panes. Exit 0 means complete, 2 means partial, and 1 means failed."
);
pub(super) const COMPARE_VERB: &str = "compare-linux-triage";
pub(super) const COMPARE_HELP: &str = "w11term-cli compare-linux-triage BEFORE AFTER | BUNDLE\n  [--scope summary|disks|interfaces|cpus|processes] [--query TEXT] [--changes-only | --all-rows] [--format json|text|bundle] [--output-file PATH]";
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
    "w11term-cli check-linux-triage BEFORE AFTER | BUNDLE [--settings-file PATH] [--output-file PATH]",
    "Supply a settings file or at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const SAVE_SETTINGS_HELP: &str = budget_help!(
    "w11term-cli save-linux-triage-budget-settings [--output-file PATH]",
    "Set at least one inclusive limit. Omit --output-file to write the settings JSON to stdout."
);

pub(super) fn parse_many(args: impl Iterator<Item = String>) -> Result<Request> {
    let mut args = args.peekable();
    let mut targets = Vec::new();
    let mut output_directory = None;
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--target" => {
                let value = value()?;
                let (pane, generation) = value
                    .split_once(':')
                    .context("--target requires PANE:GENERATION")?;
                targets.push(LinuxTriageTarget {
                    pane: pane
                        .parse()
                        .context("--target requires a positive pane ID")?,
                    connection_generation: generation
                        .parse()
                        .context("--target requires a positive connection generation")?,
                });
            }
            "--output-directory" => {
                ensure!(
                    output_directory.is_none(),
                    "specify --output-directory only once"
                );
                output_directory = Some(path::absolute(value()?)?);
            }
            _ => bail!("unknown option {flag} for {MANY_VERB}"),
        }
    }
    validate_linux_triage_targets(&targets)?;
    Ok(Request::LinuxTriageMany {
        targets,
        output_directory: output_directory
            .context("Provide --output-directory for the Linux triage reports")?,
    })
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, options) = CompareInput::split(args)?;
    let mut args = options.iter();
    let mut format = None;
    let mut scope = None;
    let mut query = None;
    let mut changes_only = None;
    let mut output_file = None;
    while let Some(flag) = args.next() {
        if matches!(flag.as_str(), "--changes-only" | "--all-rows") {
            ensure!(
                changes_only.replace(flag == "--changes-only").is_none(),
                "Specify --changes-only or --all-rows once"
            );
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
    ensure!(
        matches!(format, None | Some("json" | "text" | "bundle")),
        "--format requires json, text, or bundle"
    );
    let scope = match scope {
        None => None,
        Some("summary") => Some(Scope::Summary),
        Some("disks") => Some(Scope::Disks),
        Some("interfaces") => Some(Scope::Interfaces),
        Some("cpus") => Some(Scope::Cpus),
        Some("processes") => Some(Scope::Processes),
        Some(_) => bail!("--scope requires summary, disks, interfaces, cpus, or processes"),
    };
    let (mut comparison, mut filter) = input.load()?;
    if let Some(scope) = scope.filter(|scope| *scope != comparison.scope()) {
        comparison = comparison.with_scope(scope);
    }
    if let Some(query) = query {
        filter.query = query.to_owned();
    }
    if let Some(changes_only) = changes_only {
        filter.changes_only = changes_only;
    }
    offline::write_report(stdout, output_file, |dest| match format {
        Some("text") => comparison.write_filtered_report(&filter, dest),
        Some("bundle") => comparison.write_bundle(&filter, dest),
        _ => comparison.write_filtered_json(&filter, dest),
    })
}

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, options) = CompareInput::split(args)?;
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
    let (comparison, _) = input.load()?;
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

enum CompareInput<'a> {
    Reports(&'a str, &'a str),
    Bundle(&'a Path),
}

impl<'a> CompareInput<'a> {
    fn split(args: &'a [String]) -> Result<(Self, &'a [String])> {
        let [first, rest @ ..] = args else {
            bail!("Provide the Before and After triage reports or one comparison bundle");
        };
        ensure!(
            !first.is_empty() && !first.starts_with("--"),
            "Provide the Before and After triage reports or one comparison bundle"
        );
        match rest {
            [after, options @ ..] if !after.starts_with("--") => {
                ensure!(!after.is_empty(), "Provide the After triage report");
                Ok((Self::Reports(first, after), options))
            }
            _ => Ok((Self::Bundle(Path::new(first)), rest)),
        }
    }

    fn load(self) -> Result<(Comparison, Filter)> {
        match self {
            Self::Reports(before, after) => {
                Ok((load_comparison(before, after)?, Filter::default()))
            }
            Self::Bundle(path) => Comparison::load_bundle(path)
                .with_context(|| format!("Opening comparison bundle {}", path.display())),
        }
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
