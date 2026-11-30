use super::{offline, open_comparison, open_excerpt_comparison, parse_elapsed, parse_pair};
use crate::health::check_exit_code;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::json;
use std::{io::Write, ops::Range, path, process::ExitCode};
use w11term::ssh::{
    CaptureReportVerification, PacketBudgetTarget, PacketCaptureComparison, PacketServiceEndpoint,
    health::saved::Outcome,
};

pub(crate) const CHECK_VERB: &str = "check-packet-captures";
pub(crate) const CHECK_EXCERPTS_VERB: &str = "check-packet-excerpts";

macro_rules! budget_help {
    ($invocation:literal) => {
        concat!(
            $invocation,
            " [--elapsed-ns START:END] [--output-file PATH]\n",
            "Use at most one traffic scope flag.\n",
            "  --ip-pair A,B | --tcp-pair A:PORT,B:PORT | --udp-pair A:PORT,B:PORT\n",
            "  --tcp-service PORT|IP:PORT | --udp-service PORT|IP:PORT\n",
            "Set at least one limit: --max-packet-increase N, --max-packet-decrease N, ",
            "--max-original-byte-increase N, or --max-original-byte-decrease N.\n",
            "Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
        )
    };
}

pub(crate) const CHECK_HELP: &str = budget_help!(
    "w11term-cli check-packet-captures BEFORE AFTER [--before-report PATH] [--after-report PATH]"
);
pub(crate) const CHECK_EXCERPTS_HELP: &str =
    budget_help!("w11term-cli check-packet-excerpts FOLDER|ZIP");

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Metric {
    PacketIncrease,
    PacketDecrease,
    OriginalByteIncrease,
    OriginalByteDecrease,
}

impl Metric {
    fn for_flag(flag: &str) -> Result<Self> {
        Ok(match flag {
            "--max-packet-increase" => Self::PacketIncrease,
            "--max-packet-decrease" => Self::PacketDecrease,
            "--max-original-byte-increase" => Self::OriginalByteIncrease,
            "--max-original-byte-decrease" => Self::OriginalByteDecrease,
            _ => bail!("Unknown packet check option {flag}"),
        })
    }

    fn observed(self, comparison: &PacketCaptureComparison) -> Option<u64> {
        let delta = comparison
            .conversation
            .as_ref()
            .or(comparison.service.as_ref())
            .map_or(comparison.totals_delta.as_ref(), |selected| {
                selected.totals_delta.as_ref()
            })?;
        let directed = match self {
            Self::PacketIncrease => delta.packets,
            Self::PacketDecrease => -delta.packets,
            Self::OriginalByteIncrease => delta.original_bytes,
            Self::OriginalByteDecrease => -delta.original_bytes,
        };
        Some(directed.max(0) as u64)
    }
}

#[derive(Serialize)]
struct Evaluation {
    metric: Metric,
    maximum: u64,
    observed: Option<u64>,
    outcome: Outcome,
}

#[derive(Default)]
struct Options<'a> {
    elapsed: Option<Range<i128>>,
    target: Option<PacketBudgetTarget>,
    output: Option<&'a str>,
    reports: [Option<&'a str>; 2],
    budgets: Vec<(Metric, u64)>,
}

impl<'a> Options<'a> {
    fn parse(args: &'a [String], allow_reports: bool) -> Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?;
            match flag {
                "--output-file" => {
                    ensure!(
                        options.output.replace(value).is_none(),
                        "Specify {flag} only once"
                    );
                }
                "--elapsed-ns" => {
                    let elapsed = parse_elapsed(value)?;
                    ensure!(!elapsed.is_empty(), "Choose a nonempty elapsed interval");
                    ensure!(
                        options.elapsed.replace(elapsed).is_none(),
                        "Specify {flag} only once"
                    );
                }
                "--ip-pair" | "--tcp-pair" | "--udp-pair" | "--tcp-service" | "--udp-service" => {
                    ensure!(
                        options.target.is_none(),
                        "Specify only one conversation pair or service"
                    );
                    options.target = Some(match flag {
                        "--tcp-service" | "--udp-service" => PacketBudgetTarget::Service {
                            protocol: if flag == "--tcp-service" { 6 } else { 17 },
                            endpoint: parse_service(value)?,
                        },
                        _ => PacketBudgetTarget::Conversation {
                            endpoints: parse_pair(flag, value)?,
                        },
                    });
                }
                "--before-report" | "--after-report" => {
                    ensure!(
                        allow_reports,
                        "Capture reports apply to the original packet files"
                    );
                    let side = usize::from(flag == "--after-report");
                    ensure!(
                        options.reports[side].replace(value).is_none(),
                        "Specify {flag} only once"
                    );
                }
                _ => {
                    let metric = Metric::for_flag(flag)?;
                    ensure!(
                        options
                            .budgets
                            .iter()
                            .all(|&(current, _)| current != metric),
                        "Specify {flag} only once"
                    );
                    let maximum = value
                        .parse::<u64>()
                        .with_context(|| format!("{flag} requires a nonnegative integer"))?;
                    options.budgets.push((metric, maximum));
                }
            }
        }
        ensure!(
            !options.budgets.is_empty(),
            "Specify at least one packet comparison limit"
        );
        Ok(options)
    }
}

fn parse_service(text: &str) -> Result<PacketServiceEndpoint> {
    if let Ok(port) = text.parse() {
        return Ok(PacketServiceEndpoint::Port(port));
    }
    Ok(PacketServiceEndpoint::Socket(text.parse().context(
        "Choose a service port or IP:PORT, with brackets around IPv6 addresses",
    )?))
}

pub(crate) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [before, after, options @ ..] = args else {
        bail!("Provide the Before and After captures");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide the Before and After captures"
    );
    let options = Options::parse(options, true)?;
    let (comparison, reports) = if options.reports == [None; 2] && options.target.is_none() {
        (
            open_comparison(before, after, options.elapsed.clone())?,
            [None, None],
        )
    } else {
        let [before_report, after_report] = options
            .reports
            .map(|report| report.map(path::absolute).transpose());
        let report_paths = [before_report?, after_report?];
        let reports = report_paths.each_ref().map(|report| report.as_deref());
        let paths = [path::absolute(before)?, path::absolute(after)?];
        match options.target {
            Some(target) => PacketCaptureComparison::compare_selected(
                paths,
                options.elapsed.clone(),
                target,
                reports,
            )?,
            None => PacketCaptureComparison::compare_with_reports(
                paths,
                options.elapsed.clone(),
                reports,
            )?,
        }
    };
    run(options, stdout, comparison, reports)
}

pub(crate) fn check_excerpts(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (source, options) = args
        .split_first()
        .filter(|(source, _)| !source.is_empty() && !source.starts_with("--"))
        .context("Provide a packet excerpt folder or ZIP")?;
    let options = Options::parse(options, false)?;
    let comparison = open_excerpt_comparison(source, options.elapsed.clone(), options.target)?;
    run(options, stdout, comparison, [None, None])
}

#[derive(Serialize)]
struct ReportIssue {
    side: Option<&'static str>,
    reason: &'static str,
}

fn report_issues(
    reports: &[Option<CaptureReportVerification>; 2],
    elapsed: bool,
) -> Vec<ReportIssue> {
    let mut issues = Vec::new();
    let details = reports
        .each_ref()
        .map(|report| report.as_ref().and_then(|report| report.details.as_deref()));
    for (side, details) in ["before", "after"].into_iter().zip(details) {
        let Some(details) = details else { continue };
        for (applies, reason) in [
            (
                details.dropped_by_kernel.is_some_and(|count| count > 0),
                "kernel_drops",
            ),
            (
                details
                    .rotation
                    .as_ref()
                    .is_some_and(|rotation| rotation.overwritten_files > 0),
                "overwritten_files",
            ),
            (
                !elapsed && matches!(details.stop_reason.as_str(), "stopped" | "byte-budget"),
                "early_stop",
            ),
        ] {
            if applies {
                issues.push(ReportIssue {
                    side: Some(side),
                    reason,
                });
            }
        }
    }
    if let [Some(before), Some(after)] = details
        && before.reviewed.options.filter != after.reviewed.options.filter
    {
        issues.push(ReportIssue {
            side: None,
            reason: "filter_mismatch",
        });
    }
    issues
}

fn run(
    options: Options<'_>,
    stdout: &mut dyn Write,
    comparison: PacketCaptureComparison,
    reports: [Option<CaptureReportVerification>; 2],
) -> Result<ExitCode> {
    let report_issues = report_issues(&reports, comparison.window.is_some());
    let coverage_issue = if !comparison.before.complete || !comparison.after.complete {
        Some("partial_scan")
    } else if comparison.totals_delta.is_none() {
        Some("incomplete_elapsed_coverage")
    } else if comparison
        .conversation
        .as_ref()
        .is_some_and(|pair| pair.totals_delta.is_none())
    {
        Some("incomplete_conversation_coverage")
    } else if comparison
        .service
        .as_ref()
        .is_some_and(|service| service.totals_delta.is_none())
    {
        Some("incomplete_service_coverage")
    } else if !report_issues.is_empty() {
        Some("capture_report_coverage")
    } else {
        None
    };
    let checks: Vec<_> = options
        .budgets
        .into_iter()
        .map(|(metric, maximum)| {
            let observed = metric.observed(&comparison);
            let outcome = match (coverage_issue, observed) {
                (Some(_), _) | (_, None) => Outcome::Inconclusive,
                (None, Some(value)) if value > maximum => Outcome::Exceeded,
                (None, Some(_)) => Outcome::Passed,
            };
            Evaluation {
                metric,
                maximum,
                observed,
                outcome,
            }
        })
        .collect();
    let outcome = if coverage_issue.is_some() {
        Outcome::Inconclusive
    } else if checks
        .iter()
        .any(|check| check.outcome == Outcome::Exceeded)
    {
        Outcome::Exceeded
    } else {
        Outcome::Passed
    };
    let mut report = json!({
        "kind": "w11term-packet-capture-check",
        "version": 1,
        "outcome": outcome,
        "before": comparison.before,
        "after": comparison.after,
        "window": comparison.window,
        "totals_delta": comparison.totals_delta,
        "coverage_issue": coverage_issue,
        "checks": checks,
    });
    if let Some(conversation) = &comparison.conversation {
        report["conversation"] = json!(conversation);
    }
    if let Some(service) = &comparison.service {
        report["service"] = json!(service);
    }
    let [before, after] = reports.each_ref().map(|report| report.as_ref().map(|report| {
        let details = report.details.as_deref();
        json!({
            "bytes": report.bytes,
            "sha256": report.sha256,
            "filter": details.map(|details| &details.reviewed.options.filter),
            "stop_reason": details.map(|details| &details.stop_reason),
            "dropped_by_kernel": details.and_then(|details| details.dropped_by_kernel),
            "overwritten_files": details.and_then(|details| details.rotation.as_ref()).map(|rotation| rotation.overwritten_files),
        })
    }));
    if before.is_some() || after.is_some() {
        report["capture_reports"] = json!({"before": before, "after": after});
        report["capture_issues"] = json!(report_issues);
    }
    offline::write_report(stdout, options.output, |output| {
        serde_json::to_writer_pretty(&mut *output, &report)?;
        writeln!(output)
    })?;
    Ok(check_exit_code(outcome))
}
