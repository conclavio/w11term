use super::{
    diagnostics::{CaptureFlags, capture_report_arg, read_capture_flags},
    offline,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap, io::Write, num::NonZeroU32, path, path::PathBuf, process::ExitCode,
    sync::Arc,
};
use w11term::{
    control::{Reply, Request, SyscallFilter, SyscallOptions, SyscallSelection},
    ssh::verify_syscall_capture_report,
    syscall_trace::{
        ChangeCheckStatus, Comparison, ComparisonAlignment, ComparisonKind, ComparisonOptions,
        ComparisonScope, ComparisonTimeWindow, SummaryBudget, SummaryBudgetMetric,
        SummaryBudgetStatus, SummaryComparison, SummarySort, TimingThresholds, Trace, TraceInput,
        milliseconds_to_ns,
    },
};

pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] preview-syscall-capture --pane ID (TARGET [TRACE OPTIONS] | --settings-file PATH)\n",
    "  For an SSH Health selection add --connection-generation N --process-start-ticks N [--thread-start-ticks N]\n",
    "w11term-cli [--pid PID] capture-syscalls --pane ID (TARGET [TRACE OPTIONS] | --settings-file PATH) ",
    "--connection-generation N --review-id ID --job-id HEX --output-file PATH [--report-file PATH]\n",
    "w11term-cli [--pid PID] stop-syscall-capture --pane ID --connection-generation N --job-id HEX\n",
    "TARGET: --program PROGRAM [--arg ARG ...] [--directory PATH] | --attach-pid PID [--attach-tid TID]\n",
    "TRACE OPTIONS: [--seconds N] [--max-mib N] ",
    "[--string-size N] [--filter all|files|processes|network]",
);

pub(super) const VERIFY_REPORT_VERB: &str = "verify-syscall-capture-report";
pub(super) const VERIFY_REPORT_HELP: &str =
    "w11term-cli verify-syscall-capture-report TRACE REPORT [--save-settings PATH]";

pub(super) fn verify_report(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let offline::CaptureReportPaths {
        capture,
        report,
        settings,
    } = offline::CaptureReportPaths::parse(args)?;
    let verified = verify_syscall_capture_report(&capture, &report)?;
    if let Some(path) = &settings {
        let contents = verified.reviewed.options.clone().settings_json()?;
        w11term::transcript::save(path, &contents, false)
            .context("Saving verified syscall capture settings")?;
    }
    let mut result = serde_json::json!({
        "capture_path": capture,
        "report_path": report,
        "report": verified,
    });
    if let Some(path) = settings {
        result["settings_path"] = serde_json::json!(path);
    }
    let reply = Reply::from_result(Ok(result));
    serde_json::to_writer(&mut *stdout, &reply)?;
    writeln!(stdout)?;
    Ok(())
}

const TRACE_FLAGS: &[&str] = &[
    "--program",
    "--attach-pid",
    "--attach-tid",
    "--arg",
    "--directory",
    "--seconds",
    "--max-mib",
    "--string-size",
    "--filter",
];

pub(super) const SAVE_SETTINGS_VERB: &str = "save-syscall-capture-settings";
pub(super) const SAVE_SETTINGS_HELP: &str = concat!(
    "w11term-cli save-syscall-capture-settings --program PROGRAM [--arg ARG ...] ",
    "[--directory PATH] [--seconds N] [--max-mib N] [--string-size N] ",
    "[--filter all|files|processes|network] [--output-file PATH]",
);

pub(super) fn save_settings(args: &[String], output: &mut dyn Write) -> Result<()> {
    let mut inputs = read_capture_flags(SAVE_SETTINGS_VERB, args.iter().cloned(), |flag| {
        TRACE_FLAGS.contains(&flag) || flag == "--output-file"
    })?;
    let json = capture_options(&mut inputs.flags, inputs.arguments)?.settings_json()?;
    offline::write_report(
        output,
        inputs.flags.get("--output-file").map(String::as_str),
        |writer| writer.write_all(json.as_bytes()),
    )
}

pub(super) const INSPECT_VERB: &str = "inspect-syscall-trace";
pub(super) const INSPECT_HELP: &str = concat!(
    "w11term-cli inspect-syscall-trace --trace PATH [--trace PATH ...] ",
    "[--report PATH] [--pid PID] [--sort total|slowest|calls|errors|p95] [--output-file PATH]",
);

pub(super) fn inspect_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut args = args.iter();
    let mut traces = Vec::new();
    let mut report = None;
    let mut pid = None;
    let mut sort = None;
    let mut output_file = None;
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--trace" => traces.push(path::absolute(value()?)?),
            "--report" => {
                ensure!(report.is_none(), "specify {flag} only once");
                report = Some(path::absolute(value()?)?);
            }
            "--pid" => {
                ensure!(pid.is_none(), "specify {flag} only once");
                pid = Some(parse_pid(flag, value()?)?.get());
            }
            "--sort" => {
                ensure!(sort.is_none(), "specify {flag} only once");
                sort = Some(parse_summary_sort(value()?)?);
            }
            "--output-file" => {
                ensure!(output_file.is_none(), "specify {flag} only once");
                output_file = Some(value()?.as_str());
            }
            _ => bail!("unknown option {flag} for {INSPECT_VERB}"),
        }
    }
    ensure!(!traces.is_empty(), "provide at least one --trace file");
    let trace = TraceInput::new(traces, report)
        .open()
        .context("Reading the syscall trace")?;
    let summary = trace.summarize(pid);
    offline::write_report(stdout, output_file, |dest| {
        summary.write_json(&trace, sort.unwrap_or_default(), dest)
    })
}

pub(super) const COMPARE_SUMMARIES_VERB: &str = "compare-syscall-summaries";
pub(super) const COMPARE_SUMMARIES_HELP: &str = concat!(
    "w11term-cli compare-syscall-summaries --working PATH [--working PATH ...] ",
    "--failing PATH [--failing PATH ...] [--working-pid PID] [--failing-pid PID] ",
    "[--working-report PATH] [--failing-report PATH] ",
    "[--filter NAME] [--sort total|slowest|calls|errors|p95] [--output-file PATH]\n",
    "[--max-total-increase-ms [SYSCALL=]MS] [--max-slowest-increase-ms [SYSCALL=]MS]\n",
    "[--max-p95-increase-ms [SYSCALL=]MS]\n",
    "[--max-call-increase [SYSCALL=]N] [--max-error-increase [SYSCALL=]N] ",
    "[--max-errno-increase [SYSCALL:]ERRNO=N]\n",
    "Repeat a budget option to set limits for different syscalls.",
);

pub(super) fn compare_summaries(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let mut args = args.iter();
    let [mut working, mut failing] = [Vec::new(), Vec::new()];
    let mut reports = [None, None];
    let mut pids = [None; 2];
    let mut sort = None;
    let mut filter = None;
    let mut output_file = None;
    let mut budgets: Vec<SummaryBudget> = Vec::new();
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--working" => working.push(path::absolute(value()?)?),
            "--failing" => failing.push(path::absolute(value()?)?),
            "--working-report" | "--failing-report" => {
                capture_report_arg(flag, value()?, &mut reports)?;
            }
            "--working-pid" | "--failing-pid" => {
                let pid = &mut pids[usize::from(flag == "--failing-pid")];
                ensure!(pid.is_none(), "specify {flag} only once");
                *pid = Some(parse_pid(flag, value()?)?.get());
            }
            "--sort" => {
                ensure!(sort.is_none(), "specify {flag} only once");
                sort = Some(parse_summary_sort(value()?)?);
            }
            "--max-total-increase-ms"
            | "--max-slowest-increase-ms"
            | "--max-p95-increase-ms"
            | "--max-call-increase"
            | "--max-error-increase" => {
                let metric = match flag.as_str() {
                    "--max-total-increase-ms" => SummaryBudgetMetric::Total,
                    "--max-slowest-increase-ms" => SummaryBudgetMetric::Slowest,
                    "--max-p95-increase-ms" => SummaryBudgetMetric::P95,
                    "--max-call-increase" => SummaryBudgetMetric::Calls,
                    _ => SummaryBudgetMetric::Errors,
                };
                let value = value()?.trim();
                let (syscall, value) = value
                    .split_once('=')
                    .map_or((None, value), |(name, limit)| (Some(name), limit));
                let maximum = if metric.is_duration() {
                    milliseconds_to_ns(value).with_context(|| {
                        format!(
                            "{flag} requires nonnegative milliseconds with up to six decimal places"
                        )
                    })?
                } else {
                    value
                        .parse::<u64>()
                        .with_context(|| format!("{flag} requires a nonnegative whole number"))?
                };
                let budget = SummaryBudget::new(metric, maximum, syscall)?;
                ensure!(
                    !budgets.iter().any(|other| other.same_target(&budget)),
                    "specify {flag} only once per syscall scope"
                );
                budgets.push(budget);
            }
            "--max-errno-increase" => {
                let (target, maximum) = value()?
                    .trim()
                    .split_once('=')
                    .context("--max-errno-increase requires ERRNO=N")?;
                let (syscall, code) = target
                    .split_once(':')
                    .map_or((None, target), |(name, code)| (Some(name), code));
                let metric = SummaryBudgetMetric::for_errno(code)
                    .context("--max-errno-increase requires an uppercase errno such as EACCES")?;
                let maximum = maximum.parse::<u64>().context(
                    "--max-errno-increase requires a nonnegative whole number after '='",
                )?;
                let budget = SummaryBudget::new(metric, maximum, syscall)?;
                ensure!(
                    !budgets.iter().any(|other| other.same_target(&budget)),
                    "specify --max-errno-increase only once per errno ({code}) in each syscall scope"
                );
                budgets.push(budget);
            }
            "--filter" | "--output-file" => {
                let target = if flag == "--filter" {
                    &mut filter
                } else {
                    &mut output_file
                };
                ensure!(target.is_none(), "specify {flag} only once");
                *target = Some(value()?.as_str());
            }
            _ => bail!("unknown option {flag} for {COMPARE_SUMMARIES_VERB}"),
        }
    }
    let traces = read_comparison_traces(working, failing, reports)?;
    let comparison = SummaryComparison::new(
        traces,
        pids,
        sort.unwrap_or_default(),
        filter.unwrap_or_default(),
    )?;
    let mut status = SummaryBudgetStatus::Passed;
    offline::write_report(stdout, output_file, |dest| {
        if budgets.is_empty() {
            comparison.write_json(dest)
        } else {
            status = comparison.write_json_with_budgets(&budgets, dest)?;
            Ok(())
        }
    })?;
    Ok(match status {
        SummaryBudgetStatus::Passed => ExitCode::SUCCESS,
        SummaryBudgetStatus::Exceeded => ExitCode::from(2),
        SummaryBudgetStatus::Inconclusive => ExitCode::FAILURE,
    })
}

fn parse_pid(flag: &str, value: &str) -> Result<NonZeroU32> {
    value
        .parse::<NonZeroU32>()
        .with_context(|| format!("{flag} requires a positive process ID"))
}

fn parse_summary_sort(value: &str) -> Result<SummarySort> {
    SummarySort::CHOICES
        .iter()
        .find_map(|(_, key, sort)| (*key == value).then_some(*sort))
        .context("--sort requires total, slowest, calls, errors or p95")
}

pub(super) const COMPARE_VERB: &str = "compare-syscall-traces";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-syscall-traces --working PATH [--working PATH ...] ",
    "--failing PATH [--failing PATH ...] ",
    "[--options-from-report PATH | [--filter TEXT] [--include-timing] ",
    "[--change-kind result|added|missing|count|unaligned|timing] ",
    "[--alignment reliable|uncertain] ",
    "[--working-pid PID] [--failing-pid PID] ",
    "[--min-timing-ms MS] [--min-timing-percent PERCENT] ",
    "[--time-from-ms MS] [--time-through-ms MS] ",
    "[--anchor WORKING_FILE:LINE,FAILING_FILE:LINE]] ",
    "[--working-report PATH] [--failing-report PATH] [--fail-on-change] [--output-file PATH]",
);

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let mut args = args.iter();
    let mut working = Vec::new();
    let mut failing = Vec::new();
    let mut reports = [None, None];
    let mut filter = None;
    let mut change_kind = None;
    let mut alignment = None;
    let mut pids = [None; 2];
    let mut output_file = None;
    let mut options_file = None;
    let mut include_timing = false;
    let mut minimum_ms = None;
    let mut minimum_percent = None;
    let mut time_from = None;
    let mut time_through = None;
    let mut fail_on_change = false;
    let mut anchor = None;
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--working" => working.push(path::absolute(value()?)?),
            "--failing" => failing.push(path::absolute(value()?)?),
            "--working-report" | "--failing-report" => {
                capture_report_arg(flag, value()?, &mut reports)?;
            }
            "--include-timing" => {
                ensure!(!include_timing, "specify {flag} only once");
                include_timing = true;
            }
            "--change-kind" => {
                ensure!(change_kind.is_none(), "specify {flag} only once");
                let key = value()?;
                change_kind = Some(
                    ComparisonKind::CHOICES
                        .into_iter()
                        .find(|kind| kind.key() == key)
                        .context("--change-kind requires result, added, missing, count, unaligned, or timing")?,
                );
            }
            "--alignment" => {
                ensure!(alignment.is_none(), "specify {flag} only once");
                let key = value()?;
                alignment = Some(
                    ComparisonAlignment::CHOICES
                        .into_iter()
                        .find(|alignment| alignment.key() == key)
                        .context("--alignment requires reliable or uncertain")?,
                );
            }
            "--working-pid" | "--failing-pid" => {
                let pid = &mut pids[usize::from(flag == "--failing-pid")];
                ensure!(pid.is_none(), "specify {flag} only once");
                *pid = Some(parse_pid(flag, value()?)?);
            }
            "--fail-on-change" => {
                ensure!(!fail_on_change, "specify {flag} only once");
                fail_on_change = true;
            }
            "--anchor" => {
                ensure!(anchor.is_none(), "specify {flag} only once");
                anchor = Some(value()?.as_str());
            }
            "--time-from-ms" | "--time-through-ms" => {
                let target = if flag == "--time-from-ms" {
                    &mut time_from
                } else {
                    &mut time_through
                };
                ensure!(target.is_none(), "specify {flag} only once");
                *target = Some(value()?.as_str());
            }
            "--min-timing-ms" | "--min-timing-percent" => {
                let target = if flag == "--min-timing-ms" {
                    &mut minimum_ms
                } else {
                    &mut minimum_percent
                };
                ensure!(target.is_none(), "specify {flag} only once");
                *target = Some(value()?.as_str());
            }
            "--filter" => {
                ensure!(filter.is_none(), "specify {flag} only once");
                filter = Some(value()?.as_str());
            }
            "--output-file" | "--options-from-report" => {
                let target = match flag.as_str() {
                    "--output-file" => &mut output_file,
                    _ => &mut options_file,
                };
                ensure!(target.is_none(), "specify {flag} only once");
                *target = Some(value()?.as_str());
            }
            _ => bail!("unknown option {flag} for {COMPARE_VERB}"),
        }
    }
    let ComparisonOptions {
        filter,
        scope,
        timing,
        anchor,
    } = if let Some(file) = options_file {
        ensure!(
            !include_timing
                && change_kind.is_none()
                && alignment.is_none()
                && pids.iter().all(Option::is_none)
                && filter.is_none()
                && anchor.is_none()
                && minimum_ms.is_none()
                && minimum_percent.is_none()
                && time_from.is_none()
                && time_through.is_none(),
            "--options-from-report cannot be combined with explicit comparison options"
        );
        ComparisonOptions::open_report(path::Path::new(file))?
    } else {
        let window = ComparisonTimeWindow::parse(time_from, time_through)?;
        let scope = ComparisonScope::new(include_timing, change_kind)
            .with_alignment(alignment)
            .with_time_window(window)
            .with_pids(pids);
        ensure!(
            scope.include_timing() || (minimum_ms.is_none() && minimum_percent.is_none()),
            "Timing thresholds require --include-timing or --change-kind timing"
        );
        ComparisonOptions {
            filter: filter.unwrap_or_default().to_owned(),
            scope,
            timing: TimingThresholds::parse(minimum_ms, minimum_percent)?,
            anchor: anchor.map(parse_anchor).transpose()?,
        }
    };
    let [working, failing] = read_comparison_traces(working, failing, reports)?;
    let comparison = Comparison::build_with_timing(working, failing, timing);
    let anchor = anchor
        .map(|sources| {
            comparison.timing_anchor_for_sources(sources).with_context(|| {
                let origin = if options_file.is_some() { "The report's timing reference" } else { "--anchor" };
                format!("{origin} must identify a reliably aligned call with a usable time in each trace")
            })
        })
        .transpose()?;
    let mut exit = ExitCode::SUCCESS;
    offline::write_report(stdout, output_file, |dest| {
        if fail_on_change {
            let status = comparison.write_scoped_change_check(&filter, scope, anchor, dest)?;
            exit = match status {
                ChangeCheckStatus::Unchanged => ExitCode::SUCCESS,
                ChangeCheckStatus::Changed => ExitCode::from(2),
                ChangeCheckStatus::Inconclusive => ExitCode::FAILURE,
            };
            Ok(())
        } else {
            comparison.write_scoped_json(&filter, scope, anchor, dest)
        }
    })?;
    Ok(exit)
}

fn read_comparison_traces(
    working: Vec<PathBuf>,
    failing: Vec<PathBuf>,
    reports: [Option<PathBuf>; 2],
) -> Result<[Arc<Trace>; 2]> {
    for (side, files, report) in [
        ("working", &working, &reports[0]),
        ("failing", &failing, &reports[1]),
    ] {
        ensure!(
            !files.is_empty(),
            "provide at least one --{side} trace file"
        );
        ensure!(
            report.is_none() || files.len() == 1,
            "--{side}-report requires exactly one --{side} trace file"
        );
    }
    let [working_report, failing_report] = reports;
    let open = |paths, capture_report| TraceInput::new(paths, capture_report).open().map(Arc::new);
    Ok([
        open(working, working_report).context("Reading the working trace")?,
        open(failing, failing_report).context("Reading the failing trace")?,
    ])
}

fn parse_anchor(value: &str) -> Result<[(usize, u32); 2]> {
    fn source(value: &str) -> Option<(usize, u32)> {
        let (file, line) = value.split_once(':')?;
        let file = file.parse().ok()?;
        let line = line.parse().ok()?;
        (file > 0 && line > 0).then_some((file, line))
    }

    let pair = value
        .split_once(',')
        .and_then(|(working, failing)| Some([source(working)?, source(failing)?]));
    pair.context("--anchor requires two one-based file and line references in WORKING_FILE:LINE,FAILING_FILE:LINE form")
}

pub(super) fn parse(
    verb: &str,
    args: impl Iterator<Item = String>,
    pane: Option<u64>,
) -> Result<Request> {
    let stop = verb == "stop-syscall-capture";
    let preview = verb == "preview-syscall-capture";
    let CaptureFlags {
        mut flags,
        arguments,
    } = read_capture_flags(verb, args, |flag| {
        matches!(flag, "--pane" | "--connection-generation")
            || preview && matches!(flag, "--process-start-ticks" | "--thread-start-ticks")
            || !preview && flag == "--job-id"
            || !preview
                && !stop
                && matches!(flag, "--output-file" | "--report-file" | "--review-id")
            || !stop && (TRACE_FLAGS.contains(&flag) || flag == "--settings-file")
    })?;
    let explicit = flags
        .remove("--pane")
        .map(|value| value.parse())
        .transpose()
        .context("--pane requires an integer")?;
    ensure!(
        pane.is_none() || explicit.is_none(),
        "Specify --pane only once"
    );
    let pane = pane
        .or(explicit)
        .filter(|&value| value > 0)
        .context("Provide a positive --pane ID")?;
    if stop {
        return Ok(Request::StopSyscallCapture {
            pane,
            connection_generation: flags
                .remove("--connection-generation")
                .context("Provide --connection-generation")?
                .parse()?,
            job_id: flags.remove("--job-id").context("Provide --job-id")?,
        });
    }
    let options = if let Some(file) = flags.remove("--settings-file") {
        ensure!(
            arguments.is_empty() && !TRACE_FLAGS.iter().any(|flag| flags.contains_key(*flag)),
            "Use --settings-file by itself for syscall capture options"
        );
        SyscallOptions::load_settings(path::Path::new(&file))?
    } else {
        capture_options(&mut flags, arguments)?
    };
    if preview {
        let selection = if flags.contains_key("--connection-generation")
            || flags.contains_key("--process-start-ticks")
            || flags.contains_key("--thread-start-ticks")
        {
            let sample = SyscallSelection {
                connection_generation: flags
                    .remove("--connection-generation")
                    .context("Provide --connection-generation from SSH Health")?
                    .parse()
                    .context("--connection-generation requires a positive integer")?,
                process_start_ticks: flags
                    .remove("--process-start-ticks")
                    .context("Provide --process-start-ticks from SSH Health")?
                    .parse()
                    .context("Invalid --process-start-ticks")?,
                thread_start_ticks: flags
                    .remove("--thread-start-ticks")
                    .map(|n| n.parse())
                    .transpose()
                    .context("Invalid --thread-start-ticks")?,
            };
            sample.validate(&options)?;
            Some(sample)
        } else {
            None
        };
        return Ok(Request::PreviewSyscallCapture {
            pane,
            options,
            selection,
        });
    }
    Ok(Request::CaptureSyscalls {
        pane,
        options,
        connection_generation: flags
            .remove("--connection-generation")
            .context("Provide --connection-generation from the review")?
            .parse()?,
        review_id: flags
            .remove("--review-id")
            .context("Provide --review-id from the review")?,
        job_id: flags
            .remove("--job-id")
            .context("Provide a unique --job-id")?,
        output_file: path::absolute(
            flags
                .remove("--output-file")
                .context("Provide --output-file")?,
        )?,
        report_file: flags
            .remove("--report-file")
            .map(path::absolute)
            .transpose()?,
    })
}

fn capture_options(
    flags: &mut BTreeMap<String, String>,
    arguments: Vec<String>,
) -> Result<SyscallOptions> {
    let target_pid = flags
        .remove("--attach-pid")
        .map(|pid| pid.parse())
        .transpose()
        .context("Invalid Linux process ID")?;
    let target_tid = flags
        .remove("--attach-tid")
        .map(|tid| tid.parse())
        .transpose()
        .context("Invalid Linux thread ID")?;
    ensure!(
        target_tid.is_none() || target_pid.is_some(),
        "--attach-tid requires --attach-pid"
    );
    let program = if target_pid.is_some() {
        ensure!(
            !flags.contains_key("--program")
                && !flags.contains_key("--directory")
                && arguments.is_empty(),
            "Use --attach-pid without --program, --arg or --directory"
        );
        String::new()
    } else {
        flags
            .remove("--program")
            .context("Provide --program or --attach-pid")?
    };
    SyscallOptions {
        target_pid,
        target_tid,
        program,
        arguments,
        directory: flags.remove("--directory").unwrap_or_default(),
        seconds: flags
            .remove("--seconds")
            .map(|value| value.parse())
            .transpose()
            .context("Invalid trace duration")?
            .unwrap_or(SyscallOptions::DEFAULT_SECONDS),
        max_mib: flags
            .remove("--max-mib")
            .map(|value| value.parse())
            .transpose()
            .context("Invalid trace budget")?
            .unwrap_or(SyscallOptions::DEFAULT_MAX_MIB),
        string_size: flags
            .remove("--string-size")
            .map(|value| value.parse())
            .transpose()
            .context("Invalid trace string size")?
            .unwrap_or(SyscallOptions::DEFAULT_STRING_SIZE),
        filter: match flags.remove("--filter").as_deref() {
            None | Some("all") => SyscallFilter::All,
            Some("files") => SyscallFilter::Files,
            Some("processes") => SyscallFilter::Processes,
            Some("network") => SyscallFilter::Network,
            Some(_) => bail!("Choose --filter all, files, processes or network"),
        },
    }
    .validate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attaching_requires_a_single_live_pid_and_does_not_export_it() {
        let review = |args: &[&str]| {
            parse(
                "preview-syscall-capture",
                args.iter().map(|s| s.to_string()),
                Some(7),
            )
        };
        let Request::PreviewSyscallCapture { options, .. } =
            review(&["--attach-pid", "42", "--seconds", "7"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(options.target_pid, Some(42));
        assert_eq!(options.target_tid, None);
        assert_eq!(options.seconds, 7);
        assert!(options.settings_json().is_err());
        for invalid in ["0", "-1", "42,43", "42;exit", "99999999"] {
            assert!(review(&["--attach-pid", invalid]).is_err());
        }
        for invalid in ["0", "-1", "43,44", "43;exit", "4194305", "4294967296"] {
            assert!(review(&["--attach-pid", "42", "--attach-tid", invalid]).is_err());
        }
        assert!(review(&["--attach-tid", "43"]).is_err());
        assert!(review(&["--program", "/bin/true", "--attach-tid", "43"]).is_err());
        let thread =
            |flag, value| review(&["--attach-pid", "42", "--attach-tid", "43", flag, value]);
        assert!(thread("--attach-tid", "44").is_err());
        for flag in ["--program", "--directory", "--arg"] {
            assert!(review(&["--attach-pid", "42", flag, "/bin/true"]).is_err());
            assert!(thread(flag, "/bin/true").is_err());
        }
    }

    #[test]
    fn preview_and_capture_send_both_ids_for_a_single_thread() {
        let args = ["--attach-tid", "4194304", "--attach-pid", "42"];
        let Request::PreviewSyscallCapture { options, .. } = parse(
            "preview-syscall-capture",
            args.into_iter().map(String::from),
            Some(7),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(options.target_pid, Some(42));
        assert_eq!(options.target_tid, Some(4_194_304));
        assert!(options.program.is_empty());
        assert!(options.clone().settings_json().is_err());
        let capture = parse(
            "capture-syscalls",
            args.into_iter()
                .chain([
                    "--connection-generation",
                    "6",
                    "--review-id",
                    "fresh-review",
                    "--job-id",
                    "1234567890abcdef1234567890abcdef",
                    "--output-file",
                    "thread.strace",
                ])
                .map(String::from),
            Some(7),
        )
        .unwrap();
        let capture = serde_json::to_value(capture).unwrap();
        assert_eq!(capture["options"]["target_pid"], 42);
        assert_eq!(capture["options"]["target_tid"], 4_194_304);
        assert_eq!(capture["options"], serde_json::to_value(options).unwrap());
    }

    #[test]
    fn sampled_previews_require_a_complete_identity_and_match_the_target_scope() {
        let parse_preview = |args: &[&str]| {
            parse(
                "preview-syscall-capture",
                args.iter().map(|arg| arg.to_string()),
                Some(3),
            )
        };
        let args = [
            "--attach-pid",
            "42",
            "--connection-generation",
            "11",
            "--process-start-ticks",
            "700",
            "--attach-tid",
            "43",
            "--thread-start-ticks",
            "710",
        ];
        let wire = |args: &[&str]| serde_json::to_value(parse_preview(args).unwrap()).unwrap();
        let request = wire(&args);
        let expected = serde_json::json!({
            "connection_generation": 11, "process_start_ticks": 700, "thread_start_ticks": 710,
        });
        assert_eq!(request["selection"], expected);
        let decoded: Request = serde_json::from_value(request).unwrap();
        assert_eq!(
            serde_json::to_value(decoded).unwrap()["selection"],
            expected
        );
        assert!(wire(&args[..2]).get("selection").is_none());
        assert_eq!(
            wire(&args[..6])["selection"],
            serde_json::json!({
                "connection_generation": 11, "process_start_ticks": 700
            })
        );
        for index in [2, 4, 6, 8] {
            let mut missing = args.to_vec();
            missing.drain(index..index + 2);
            assert!(parse_preview(&missing).is_err());
            let mut bad = args;
            bad[index + 1] = if index == 2 { "0" } else { "-1" };
            assert!(parse_preview(&bad).is_err());
            assert!(parse_preview(&[&args[..], &args[index..index + 2]].concat()).is_err());
        }
        assert!(parse_preview(&[&["--program", "true"][..], &args[2..6]].concat()).is_err());
    }

    #[test]
    fn repeated_program_arguments_remain_literal() {
        let request = parse(
            "preview-syscall-capture",
            [
                "--program",
                "/bin/cat",
                "--arg",
                "--",
                "--arg",
                "a 'file'\n$",
                "--filter",
                "files",
            ]
            .into_iter()
            .map(str::to_owned),
            Some(7),
        )
        .unwrap();
        let Request::PreviewSyscallCapture {
            pane: 7,
            options,
            selection: None,
        } = request
        else {
            panic!()
        };
        assert_eq!(options.arguments, ["--", "a 'file'\n$"]);
        assert!(matches!(options.filter, SyscallFilter::Files));
    }

    #[test]
    fn settings_supply_options_for_a_new_preview_and_reviewed_capture() {
        let directory = tempfile::tempdir().unwrap();
        let settings = directory.path().join("syscall settings.json");
        let options = SyscallOptions {
            target_pid: None,
            target_tid: None,
            program: "/bin/cat".into(),
            arguments: vec!["--".into(), "a 'file'\n$".into(), String::new()],
            directory: "/var/tmp".into(),
            seconds: 7,
            max_mib: 3,
            string_size: 96,
            filter: SyscallFilter::Files,
        };
        std::fs::write(&settings, options.clone().settings_json().unwrap()).unwrap();
        let file = settings.to_str().unwrap();
        let call =
            |verb, flags: &[&str]| parse(verb, flags.iter().map(|flag| (*flag).into()), Some(9));
        let request = call("preview-syscall-capture", &["--settings-file", file]).unwrap();
        let Request::PreviewSyscallCapture {
            pane,
            options: preview,
            selection: None,
        } = request
        else {
            panic!()
        };
        assert_eq!(pane, 9);
        let expected = serde_json::to_value(options).unwrap();
        assert_eq!(serde_json::to_value(preview).unwrap(), expected);
        let result = call(
            "capture-syscalls",
            &[
                "--settings-file",
                file,
                "--connection-generation",
                "6",
                "--review-id",
                "fresh-review",
                "--job-id",
                "1234567890abcdef1234567890abcdef",
                "--output-file",
                "new.strace",
                "--report-file",
                "run report.json",
            ],
        )
        .unwrap();
        let Request::CaptureSyscalls {
            pane,
            options: capture,
            connection_generation,
            review_id,
            output_file,
            report_file,
            ..
        } = result
        else {
            panic!()
        };
        assert_eq!(pane, 9);
        assert_eq!(connection_generation.get(), 6);
        assert_eq!(review_id, "fresh-review");
        assert!(output_file.ends_with("new.strace"));
        assert!(report_file.unwrap().ends_with("run report.json"));
        assert_eq!(serde_json::to_value(capture).unwrap(), expected);
        for flag in TRACE_FLAGS {
            let error = call(
                "preview-syscall-capture",
                &["--settings-file", file, flag, "override"],
            )
            .unwrap_err();
            assert!(error.to_string().contains("Use --settings-file by itself"));
        }
        assert!(call("capture-syscalls", &["--settings-file", file]).is_err());
        assert!(call("stop-syscall-capture", &["--settings-file", file]).is_err());
        assert!(
            call(
                "preview-syscall-capture",
                &["--settings-file", file, "--report-file", "unused.json"]
            )
            .is_err()
        );
    }
}
