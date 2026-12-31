use super::{health::check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    io::Write,
    path::{self, Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use w11term::{
    control::{LinuxTriageTarget, Request, validate_linux_triage_targets},
    ssh::{TriageBatch, TriageBatchComparison, TriageReport},
    triage_comparison::{Budget, Comparison, Filter, Scope},
};

pub(super) const MANY_VERB: &str = "linux-triage-many";
pub(super) const MANY_HELP: &str = concat!(
    "w11term-cli [--pid PID] linux-triage-many --target PANE:GENERATION --target PANE:GENERATION ",
    "[--target PANE:GENERATION ...] --output-directory NEW_PATH\n",
    "Supply two to four distinct SSH panes. Exit 0 means complete, 2 means partial, and 1 means failed."
);
pub(super) const SEARCH_VERB: &str = "search-linux-triage";
pub(super) const SEARCH_HELP: &str = concat!(
    "w11term-cli search-linux-triage REPORT --query TEXT [--check ID] [--stream stdout|stderr]\n",
    "  [--offset N] [--limit N]\n",
    "Search one saved report offline. Use a case-insensitive literal up to 256 UTF-8 bytes on one line.\n",
    "Use --query=--config for a literal starting with two dashes. Check IDs include pidstat and dmesg.\n",
    "Offset skips matching lines (default 0). Limit sets the page size (1 to 500, default 50).\n",
    "Results include one-based source line numbers in stdout or stderr."
);
pub(super) const COMPARE_VERB: &str = "compare-linux-triage";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-linux-triage BEFORE AFTER | BUNDLE\n",
    "  [--scope summary|overview|disks|interfaces|cpus|processes] [--query TEXT] [--changes-only | --all-rows]\n",
    "  [--columns [--row N] [--interval N]] [--format json|text|bundle] [--output-file PATH]\n",
    "  --columns exports a single filtered row as JSON or text. Row and interval numbers start at 1.\n",
    "  Add --settings-file PATH with --format bundle to include limits. A plain export omits them."
);
pub(super) const SUMMARY_VERB: &str = "summarize-linux-triage-batch";
pub(super) const SUMMARY_HELP: &str = concat!(
    "w11term-cli summarize-linux-triage-batch SUMMARY [--format json|markdown] [--output-file PATH]\n",
    "Read one saved batch offline. Output uses host numbers in capture order and omits identifiers and raw text."
);
pub(super) const COMPARE_BATCHES_VERB: &str = "compare-linux-triage-batches";
pub(super) const COMPARE_BATCHES_HELP: &str = concat!(
    "w11term-cli compare-linux-triage-batches BEFORE_SUMMARY AFTER_SUMMARY\n",
    "  [--endpoint USER@HOST:PORT] [--format json|text|bundle] [--output-file PATH]\n",
    "  [--scope summary|overview|disks|interfaces|cpus|processes] [--query TEXT] [--changes-only | --all-rows]\n",
    "  [--columns [--row N] [--interval N]]\n",
    "  Without --endpoint, report fleet collection status in Before order, followed by After-only hosts.\n",
    "  Scope, filtering, column comparison and bundle export require --endpoint.\n",
    "  Add --settings-file PATH with --format bundle to include limits."
);
pub(super) const CHECK_VERB: &str = "check-linux-triage";
pub(super) const CHECK_BATCHES_VERB: &str = "check-linux-triage-batches";
pub(super) const SAVE_SETTINGS_VERB: &str = "save-linux-triage-budget-settings";
macro_rules! budget_help {
    ($usage:literal, $details:literal) => {
        concat!(
            $usage,
            "\n",
            "[--max-cpu-busy-increase-pp N] [--max-available-memory-drop-mib N]\n",
            "[--max-load-1m-increase N] [--max-load-5m-increase N] [--max-load-15m-increase N]\n",
            "[--max-process-cpu-increase-pp UID:COMMAND=N]\n",
            "[--max-logical-cpu-busy-increase-pp CPU=N] [--max-logical-cpu-io-wait-increase-pp CPU=N]\n",
            "[--max-logical-cpu-steal-increase-pp CPU=N]\n",
            "[--max-device-busy-increase-pp [DEVICE=]N] [--max-io-latency-increase-ms [DEVICE=]N]\n",
            "[--max-disk-queue-increase [DEVICE=]N]\n",
            "[--max-disk-read-increase-kib-per-second [DEVICE=]N]\n",
            "[--max-disk-write-increase-kib-per-second [DEVICE=]N]\n",
            "[--max-disk-throughput-increase-kib-per-second [DEVICE=]N]\n",
            "[--max-disk-read-iops-increase [DEVICE=]N]\n",
            "[--max-disk-write-iops-increase [DEVICE=]N]\n",
            "[--max-disk-iops-increase [DEVICE=]N]\n",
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
    "Supply a settings file or limits, or use a bundle with embedded limits. Explicit settings or flags replace embedded limits. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const CHECK_BATCHES_HELP: &str = budget_help!(
    "w11term-cli check-linux-triage-batches BEFORE_SUMMARY AFTER_SUMMARY [--settings-file PATH] [--output-file PATH]",
    "Apply a settings file or at least one limit to the whole fleet. Exit 2 for any verified breach, 1 for inconclusive evidence or an error, and 0 if every host passes."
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

pub(super) fn search_file(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (file, options) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide a saved Linux triage report")?;
    let (mut query, mut offset, mut limit) = (None, None, None);
    let (mut check, mut stream) = (None, None);
    let mut args = options.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        if let Some(value) = flag.strip_prefix("--query=") {
            ensure!(query.is_none(), "specify --query only once");
            query = Some(value);
            continue;
        }
        let target = match flag {
            "--query" => &mut query,
            "--check" => &mut check,
            "--stream" => &mut stream,
            "--offset" => &mut offset,
            "--limit" => &mut limit,
            _ => bail!("unknown option {flag} for {SEARCH_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            args.next()
                .filter(|value| !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?,
        );
    }
    let query = query.context("Provide --query TEXT")?;
    use w11term::triage_search::{self, Stream};
    let stream = match stream {
        None => None,
        Some("stdout") => Some(Stream::Stdout),
        Some("stderr") => Some(Stream::Stderr),
        _ => bail!("Use --stream stdout or --stream stderr"),
    };
    let offset = offset
        .unwrap_or("0")
        .parse::<usize>()
        .context("--offset requires a nonnegative integer")?;
    let limit = limit
        .unwrap_or("50")
        .parse::<usize>()
        .context("--limit requires an integer from 1 to 500")?;
    ensure!((1..=500).contains(&limit), "--limit must be 1 to 500");
    let report = TriageReport::load(Path::new(file))
        .with_context(|| format!("Reading the Linux triage report {file}"))?;
    let samples = &report.collection.samples;
    let selected = check
        .map(|id| {
            samples
                .iter()
                .position(|sample| sample.id == id)
                .context("Unknown --check ID in this report. Try pidstat or dmesg.")
        })
        .transpose()?;
    let mut rows = Vec::new();
    let mut total = 0usize;
    let scope = triage_search::Scope {
        sample: selected,
        stream,
    };
    for hit in triage_search::search_in(&report, query, scope)? {
        total += 1;
        if total <= offset || rows.len() == limit {
            continue;
        }
        let sample = &samples[hit.sample()];
        let stream = if hit.stream() == "stdout" {
            &sample.stdout
        } else {
            &sample.stderr
        };
        rows.push(json!({
            "id": sample.id,
            "stream": hit.stream(),
            "line": hit.line(),
            "excerpt": hit.excerpt(&report),
            "at_byte_limit": stream.at_byte_limit,
        }));
    }
    let result = json!({
        "version": 1, "total": total, "offset": offset, "limit": limit, "rows": rows,
    });
    serde_json::to_writer(&mut *stdout, &result)?;
    writeln!(stdout)?;
    Ok(())
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, options) = CompareInput::split(args)?;
    let options = CompareOptions::parse(options, COMPARE_VERB)?;
    let (comparison, filter, _) = input.load()?;
    options.write_comparison(stdout, comparison, filter)
}

pub(super) fn summarize_batch(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (file, options) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide a saved Linux triage batch summary")?;
    let (mut format, mut output_file) = (None, None);
    let mut options = options.iter().map(String::as_str);
    while let Some(flag) = options.next() {
        let target = match flag {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {SUMMARY_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            options
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?,
        );
    }
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        _ => bail!("--format must be json or markdown"),
    };
    let batch = TriageBatch::load(Path::new(file))?;
    offline::write_report(stdout, output_file, |dest| {
        w11term::triage_comparison::hosts::write_summary(&batch, dest, markdown)
    })
}

pub(super) fn compare_batches(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, options) = BatchInput::split(args)?;
    let options = CompareOptions::parse(options, COMPARE_BATCHES_VERB)?;
    if options.endpoint.is_none() {
        ensure!(
            options.format != Some("bundle"),
            "--format bundle requires --endpoint"
        );
        ensure!(
            !options.columns,
            "--columns requires --endpoint for batch comparisons"
        );
        ensure!(
            options.scope.is_none() && options.query.is_none() && options.changes_only.is_none(),
            "Scope and filtering require --endpoint"
        );
    }
    let batches = input.load()?;
    if let Some(endpoint) = options.endpoint {
        let (reports, paths) = batches.load_reports(batches.find_row(endpoint)?)?;
        let comparison = Comparison::new(reports.map(Arc::new), paths.map(Some));
        return options.write_comparison(stdout, comparison, Filter::default());
    }
    offline::write_report(stdout, options.output_file, |dest| {
        if options.format == Some("text") {
            batches.write_text(dest)
        } else {
            batches.write_json(dest)
        }
    })
}

#[derive(Default)]
struct CompareOptions<'a> {
    endpoint: Option<&'a str>,
    settings_file: Option<&'a str>,
    format: Option<&'a str>,
    scope: Option<Scope>,
    query: Option<&'a str>,
    changes_only: Option<bool>,
    columns: bool,
    row: Option<usize>,
    interval: Option<usize>,
    output_file: Option<&'a str>,
}

impl<'a> CompareOptions<'a> {
    fn parse(args: &'a [String], command: &str) -> Result<Self> {
        let mut parsed = Self::default();
        let mut args = args.iter().map(String::as_str);
        let mut scope = None;
        while let Some(flag) = args.next() {
            match flag {
                "--columns" => {
                    ensure!(!parsed.columns, "Specify --columns only once");
                    parsed.columns = true;
                    continue;
                }
                "--row" | "--interval" => {
                    let slot = if flag == "--row" {
                        &mut parsed.row
                    } else {
                        &mut parsed.interval
                    };
                    ensure!(slot.is_none(), "Specify {flag} only once");
                    let number = args
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&n| n != 0)
                        .with_context(|| format!("{flag} requires a positive integer"))?;
                    *slot = Some(number);
                    continue;
                }
                _ => {}
            }
            if matches!(flag, "--changes-only" | "--all-rows") {
                ensure!(
                    parsed
                        .changes_only
                        .replace(flag == "--changes-only")
                        .is_none(),
                    "Specify --changes-only or --all-rows once"
                );
                continue;
            }
            let target = match flag {
                "--endpoint" if command == COMPARE_BATCHES_VERB => &mut parsed.endpoint,
                "--settings-file" => &mut parsed.settings_file,
                "--format" => &mut parsed.format,
                "--scope" => &mut scope,
                "--query" => &mut parsed.query,
                "--output-file" => &mut parsed.output_file,
                _ => bail!("unknown option {flag} for {command}"),
            };
            ensure!(target.is_none(), "specify {flag} only once");
            *target = Some(
                args.next()
                    .with_context(|| format!("{flag} requires a value"))?,
            );
        }
        ensure!(
            matches!(parsed.format, None | Some("json" | "text" | "bundle")),
            "--format requires json, text, or bundle"
        );
        ensure!(
            parsed.columns || (parsed.row.is_none() && parsed.interval.is_none()),
            "--row and --interval require --columns"
        );
        ensure!(
            !parsed.columns || parsed.format != Some("bundle"),
            "--columns supports JSON or text only"
        );
        ensure!(
            parsed.settings_file.is_none() || parsed.format == Some("bundle"),
            "--settings-file requires --format bundle"
        );
        parsed.scope = match scope {
            None => None,
            Some("summary") => Some(Scope::Summary),
            Some("overview") => Some(Scope::Overview),
            Some("disks") => Some(Scope::Disks),
            Some("interfaces") => Some(Scope::Interfaces),
            Some("cpus") => Some(Scope::Cpus),
            Some("processes") => Some(Scope::Processes),
            Some(_) => {
                bail!("--scope requires summary, overview, disks, interfaces, cpus, or processes")
            }
        };
        Ok(parsed)
    }

    fn write_comparison(
        self,
        stdout: &mut dyn Write,
        mut comparison: Comparison,
        mut filter: Filter,
    ) -> Result<()> {
        if let Some(scope) = self.scope.filter(|scope| *scope != comparison.scope()) {
            comparison = comparison.with_scope(scope);
        }
        if let Some(query) = self.query {
            filter.query = query.to_owned();
        }
        if let Some(changes_only) = self.changes_only {
            filter.changes_only = changes_only;
        }
        if self.columns {
            return self.write_columns(stdout, &comparison, &filter);
        }
        let budgets = self
            .settings_file
            .map(|file| Budget::load_settings(Path::new(file)))
            .transpose()?;
        offline::write_report(stdout, self.output_file, |dest| match self.format {
            Some("text") => comparison.write_filtered_report(&filter, dest),
            Some("bundle") => comparison.write_bundle_with_budgets(
                &filter,
                comparison.bundle_position(),
                budgets.as_deref(),
                dest,
            ),
            _ => comparison.write_filtered_json(&filter, dest),
        })
    }

    fn write_columns(
        &self,
        stdout: &mut dyn Write,
        comparison: &Comparison,
        filter: &Filter,
    ) -> Result<()> {
        let matches = comparison.matching_rows(filter);
        let count = matches.len();
        ensure!(count > 0, "No matching triage comparisons");
        let row = match self.row {
            Some(row) => row,
            None if count == 1 => 1,
            None => bail!("{count} rows matched. Narrow --query or select --row 1 through {count}"),
        };
        let &index = matches
            .get(row - 1)
            .with_context(|| format!("Row {row} is outside the {count} matching rows"))?;
        let table = comparison
            .compare_columns(index, self.interval)
            .context("This row has no column comparison. Select a measured finding")?;
        // The interactive viewer falls back to its summary for a stale chart
        // selection. A script requesting one interval must never get peaks.
        ensure!(
            table.interval == self.interval,
            "The requested interval is unavailable for this row"
        );
        ensure!(
            !table.fields.is_empty(),
            "{}",
            table.issue.unwrap_or("No columns for this reading")
        );

        let bytes = if self.format == Some("text") {
            let mut text = table.copy_text().context("No columns for this reading")?;
            text.push_str("\r\n");
            text.into_bytes()
        } else {
            let change = &comparison.changes()[index];
            let fields: Vec<_> = table
                .fields
                .iter()
                .map(|field| {
                    json!({
                        "name": field.name,
                        "before": field.values[0],
                        "after": field.values[1],
                        "delta": field.delta,
                        "meaning": field.meaning,
                    })
                })
                .collect();
            let mut data = serde_json::to_vec(&json!({
                "schema_version": 1,
                "scope": comparison.scope(),
                "row": row,
                "title": comparison.title(change),
                "probe_id": comparison.reports()[0].target.probes[change.probe].id,
                "interval": table.interval,
                "before_line": table.lines[0],
                "after_line": table.lines[1],
                "issue": table.issue,
                "fields": fields,
            }))?;
            data.push(b'\n');
            data
        };
        offline::write_report(stdout, self.output_file, |dest| dest.write_all(&bytes))
    }
}

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, options) = CompareInput::split(args)?;
    let options = BudgetOptions::parse(options)?;
    let output_file = options.output_file;
    let use_embedded = matches!(input, CompareInput::Bundle(_))
        && options.settings_file.is_none()
        && options.budgets.is_empty();
    let explicit = (!use_embedded)
        .then(|| options.load_budgets())
        .transpose()?;
    let (comparison, _, embedded) = input.load()?;
    let budgets = explicit.or(embedded).context(
        "This bundle has no budget settings. Supply --settings-file or at least one triage comparison limit."
    )?;
    let report = comparison.check(&budgets);
    offline::write_report(stdout, output_file, |dest| report.write(dest))?;
    Ok(check_exit_code(report.outcome))
}

pub(super) fn check_batches(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, options) = BatchInput::split(args)?;
    let options = BudgetOptions::parse(options)?;
    let output_file = options.output_file;
    let budgets = options.load_budgets()?;
    let comparison = input.load()?;
    let report = comparison.check_budgets(&budgets)?;
    offline::write_report(stdout, output_file, |dest| report.write(dest))?;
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

    fn load_budgets(self) -> Result<Vec<Budget>> {
        if let Some(file) = self.settings_file {
            ensure!(
                self.budgets.is_empty(),
                "Use --settings-file in place of the triage limit flags"
            );
            Budget::load_settings(Path::new(file))
        } else {
            Budget::validate_limits(&self.budgets)?;
            Ok(self.budgets)
        }
    }
}

struct BatchInput<'a> {
    before: &'a Path,
    after: &'a Path,
}

impl<'a> BatchInput<'a> {
    fn split(args: &'a [String]) -> Result<(Self, &'a [String])> {
        let [before, after, options @ ..] = args else {
            bail!("Provide the Before and After Linux triage batch summaries");
        };
        ensure!(
            [before, after]
                .into_iter()
                .all(|file| !file.is_empty() && !file.starts_with("--")),
            "Provide the Before and After Linux triage batch summaries"
        );
        Ok((
            Self {
                before: Path::new(before),
                after: Path::new(after),
            },
            options,
        ))
    }

    fn load(self) -> Result<TriageBatchComparison> {
        let before =
            TriageBatch::load(self.before).context("Opening the Before Linux triage batch")?;
        let after =
            TriageBatch::load(self.after).context("Opening the After Linux triage batch")?;
        TriageBatchComparison::new(Arc::new(before), Arc::new(after))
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

    fn load(self) -> Result<(Comparison, Filter, Option<Vec<Budget>>)> {
        match self {
            Self::Reports(before, after) => {
                Ok((load_comparison(before, after)?, Filter::default(), None))
            }
            Self::Bundle(path) => Comparison::load_bundle_with_budgets(path)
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
