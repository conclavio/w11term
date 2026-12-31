use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, de::value::StrDeserializer};
use std::io::Write;
use std::{collections::BTreeMap, num::NonZeroUsize, path, path::PathBuf};
use w11term::{
    control::Request,
    diagnostic_history::{Artifact, Catalog, Edit, Kind, Store},
    options::LogLocation,
};

pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] open-diagnostic --window ID ",
    "--kind cpu-profile|triage-report|triage-comparison-bundle|triage-batch|health-snapshot|health-comparison|health-history|health-oom-evidence|health-history-comparison|health-process-handles|health-process-memory|health-process-memory-history|health-process-memory-history-comparison|health-process-memory-comparison|health-process-storage-history|health-process-storage-comparison|health-log|health-log-comparison|health-log-timeline|syscall-trace|packet-capture",
    "|group-health-report|group-health-rollout-setup|group-health-check|group-health-watch|group-health-watch-comparison|deployment-evidence|deployment-comparison-bundle|deployment-settings-package|docker-usage-recording|file-comparison ",
    "--file PATH [--file PATH ...] [--compare-with PATH ...]\n",
    "Syscall capture reports: [--working-report PATH] [--failing-report PATH]\n",
    "CPU or packet capture reports: [--before-report PATH] [--after-report PATH]\n",
    "Open one triage report with --kind triage-report [--check ID [--line N [--stream stdout|stderr]]].\n",
    "Open or compare saved batches with --kind triage-batch --file SUMMARY [--compare-with AFTER_SUMMARY].\n",
    "Open a single SSH log snapshot with --kind health-log [--line N | --at-time TIME].\n",
    "Open an archived log with --kind health-log-comparison --side before|after [--line N | --at-time TIME].",
);

pub(super) const LIST_VERB: &str = "list-saved-diagnostics";
pub(super) const LIST_HELP: &str = concat!(
    "w11term-cli list-saved-diagnostics [--kind KIND] ",
    "[--section pinned|recent|comparisons] [--path-contains TEXT]\n",
    "Read the saved Diagnostics catalog without starting w11term. ",
    "See open-diagnostic --help for kinds.",
);

fn parse_kind(value: &str) -> Result<Kind> {
    Kind::deserialize(StrDeserializer::<serde::de::value::Error>::new(value))
        .with_context(|| format!("Unknown diagnostic kind {value:?}. See open-diagnostic --help"))
}

#[derive(Clone, Copy)]
enum HistorySection {
    Pinned,
    Recent,
    Comparisons,
}

pub(super) fn list_saved(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut options = read_capture_flags(LIST_VERB, args.iter().cloned(), |flag| {
        matches!(flag, "--kind" | "--section" | "--path-contains")
    })?
    .flags;
    let kind = options
        .remove("--kind")
        .as_deref()
        .map(parse_kind)
        .transpose()?;
    let section = match options.remove("--section").as_deref() {
        None => None,
        Some("pinned") => Some(HistorySection::Pinned),
        Some("recent") => Some(HistorySection::Recent),
        Some("comparisons") => Some(HistorySection::Comparisons),
        Some(_) => bail!("Choose --section pinned, recent, or comparisons"),
    };
    let query = options
        .remove("--path-contains")
        .map(|value| value.to_lowercase());
    ensure!(
        query.as_deref() != Some(""),
        "Provide text for --path-contains"
    );
    let matches_path = |path: &PathBuf| {
        query
            .as_deref()
            .is_none_or(|query| path.to_string_lossy().to_lowercase().contains(query))
    };

    let Catalog {
        mut entries,
        mut comparisons,
        ..
    } = Store::user()?.apply(Edit::Load)?;
    entries.retain(|entry| {
        let in_section = match section {
            None => true,
            Some(HistorySection::Pinned) => entry.pinned,
            Some(HistorySection::Recent) => !entry.pinned,
            Some(HistorySection::Comparisons) => false,
        };
        in_section
            && kind.is_none_or(|kind| kind == entry.artifact.kind)
            && entry
                .artifact
                .paths
                .iter()
                .chain(&entry.capture_report)
                .any(matches_path)
    });
    comparisons.retain(|comparison| {
        matches!(section, None | Some(HistorySection::Comparisons))
            && kind.is_none_or(|kind| kind == comparison.kind)
            && comparison
                .sides
                .iter()
                .flatten()
                .chain(comparison.capture_reports.iter().flatten())
                .any(matches_path)
    });

    super::offline::write_reply(
        stdout,
        serde_json::json!({ "entries": entries, "comparisons": comparisons }),
    )
}

pub(super) struct CaptureFlags {
    pub flags: BTreeMap<String, String>,
    pub arguments: Vec<String>,
}

pub(super) fn read_capture_flags(
    verb: &str,
    mut args: impl Iterator<Item = String>,
    accepts: impl Fn(&str) -> bool,
) -> Result<CaptureFlags> {
    let mut flags = BTreeMap::new();
    let mut arguments = Vec::new();
    while let Some(flag) = args.next() {
        ensure!(accepts(&flag), "Unsupported option {flag} for {verb}");
        let value = args
            .next()
            .with_context(|| format!("{flag} requires a value"))?;
        if flag == "--arg" {
            arguments.push(value);
        } else {
            ensure!(
                flags.insert(flag.clone(), value).is_none(),
                "Specify {flag} only once"
            );
        }
    }
    Ok(CaptureFlags { flags, arguments })
}

pub(super) fn parse(mut args: impl Iterator<Item = String>) -> Result<Request> {
    let mut window = None;
    let mut kind = None;
    let mut paths = Vec::new();
    let mut compare_with = Vec::new();
    let mut reports = [None, None];
    let mut capture_reports = [None, None];
    let mut side = None;
    let mut check = None;
    let mut stream = None;
    let mut line = None;
    let mut at_time = None;
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--window" => {
                ensure!(window.is_none(), "Specify --window only once");
                let id: u64 = value()?.parse().context("Provide a positive --window ID")?;
                ensure!(id > 0, "Provide a positive --window ID");
                window = Some(id);
            }
            "--kind" => {
                ensure!(kind.is_none(), "Specify --kind only once");
                kind = Some(parse_kind(&value()?)?);
            }
            "--file" => paths.push(path::absolute(value()?)?),
            "--compare-with" => compare_with.push(path::absolute(value()?)?),
            "--check" => {
                ensure!(check.is_none(), "Specify --check only once");
                check = Some(value()?);
            }
            "--stream" => {
                ensure!(stream.is_none(), "Specify --stream only once");
                stream = Some(value()?);
            }
            "--side" => {
                ensure!(side.is_none(), "Specify --side only once");
                side = Some(value()?.parse()?);
            }
            "--line" => {
                ensure!(line.is_none(), "Specify --line only once");
                line = Some(
                    value()?
                        .parse::<NonZeroUsize>()
                        .context("Provide a positive --line number")?,
                );
            }
            "--at-time" => {
                ensure!(at_time.is_none(), "Specify --at-time only once");
                at_time = Some(value()?);
            }
            "--working-report" | "--failing-report" => {
                capture_report_arg(&flag, &value()?, &mut reports)?
            }
            "--before-report" | "--after-report" => {
                capture_report_arg(&flag, &value()?, &mut capture_reports)?
            }
            _ => bail!("Unknown open-diagnostic option {flag}"),
        }
    }
    ensure!(!paths.is_empty(), "Provide at least one --file PATH");
    let kind = kind.context("Provide --kind")?;
    ensure!(
        kind != Kind::TriageBatch || (paths.len() == 1 && compare_with.len() <= 1),
        "Use one --file PATH and at most one --compare-with PATH for Linux triage batches"
    );
    let single = paths.len() == 1 && compare_with.is_empty();
    ensure!(
        kind != Kind::FileComparison || single,
        "Open a file or pane comparison with one --file PATH"
    );
    ensure!(
        stream.is_none() || check.is_some(),
        "--stream requires --check"
    );
    ensure!(
        kind != Kind::TriageReport || line.is_none() || check.is_some(),
        "Specify --check ID to select a line in a triage report"
    );
    if let Some(check) = &check {
        ensure!(
            kind == Kind::TriageReport && single,
            "--check requires --kind triage-report with one --file PATH"
        );
        ensure!(
            side.is_none() && at_time.is_none(),
            "A triage check cannot be combined with --side or --at-time"
        );
        ensure!(
            reports.iter().chain(&capture_reports).all(Option::is_none),
            "Capture report paths cannot be combined with --check"
        );
        w11term::triage_search::Location::new(check, stream.as_deref(), line)?;
    } else if side.is_some() {
        ensure!(
            kind == Kind::HealthLogComparison && single,
            "--side requires --kind health-log-comparison with one --file PATH"
        );
    } else if line.is_some() || at_time.is_some() {
        ensure!(
            kind == Kind::HealthLog && single,
            "--line and --at-time require one saved SSH log or a comparison with --side before or after"
        );
    }
    let at_time = match LogLocation::from_args(line, at_time.as_deref())? {
        Some(LogLocation::Time(instant)) => {
            Some(instant.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
        }
        _ => None,
    };
    let [working_report, failing_report] = reports;
    let [before_report, after_report] = capture_reports;
    Ok(Request::OpenDiagnostic {
        window_id: window.context("Provide --window ID from list-windows")?,
        artifact: Artifact { kind, paths },
        check,
        stream,
        side,
        line,
        at_time,
        compare_with,
        working_report,
        failing_report,
        before_report,
        after_report,
    })
}

pub(super) fn capture_report_arg(
    flag: &str,
    value: &str,
    reports: &mut [Option<PathBuf>; 2],
) -> Result<()> {
    let report = &mut reports[usize::from(matches!(flag, "--failing-report" | "--after-report"))];
    ensure!(report.is_none(), "specify {flag} only once");
    *report = Some(path::absolute(value)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_comparison_opens_a_single_archive_without_a_second_input() -> Result<()> {
        let base = [
            "--window",
            "7",
            "--kind",
            "file-comparison",
            "--file",
            "saved pair.w11diff",
        ];
        let request = parse(base.into_iter().map(str::to_owned))?;
        let value = serde_json::to_value(request)?;
        assert_eq!(value["artifact"]["kind"], "file-comparison");
        assert_eq!(
            value["artifact"]["paths"],
            serde_json::to_value([path::absolute("saved pair.w11diff")?])?
        );
        for extra in [
            ["--file", "more.w11diff"],
            ["--compare-with", "more.w11diff"],
            ["--side", "before"],
        ] {
            assert!(parse(base.into_iter().chain(extra).map(str::to_owned)).is_err());
        }
        Ok(())
    }

    #[test]
    fn open_diagnostic_sends_one_triage_batch_manifest_per_side() -> Result<()> {
        let base = [
            "--window",
            "7",
            "--kind",
            "triage-batch",
            "--file",
            "manifest.json",
        ];
        let request = parse(base.into_iter().map(str::to_owned))?;
        let value = serde_json::to_value(request)?;
        assert_eq!(value["verb"], "open-diagnostic");
        assert_eq!(value["artifact"]["kind"], "triage-batch");
        assert_eq!(
            value["artifact"]["paths"],
            serde_json::to_value([path::absolute("manifest.json")?])?
        );
        let pair = base.into_iter().chain(["--compare-with", "after.json"]);
        let value = serde_json::to_value(parse(pair.clone().map(str::to_owned))?)?;
        assert_eq!(
            value["compare_with"],
            serde_json::to_value([path::absolute("after.json")?])?
        );
        assert_eq!(value["artifact"]["kind"], "triage-batch");
        for flag in ["--file", "--compare-with"] {
            assert!(parse(pair.clone().chain([flag, "extra.json"]).map(str::to_owned)).is_err());
        }
        assert!(
            parse(
                base.into_iter()
                    .chain(["--check", "vmstat"])
                    .map(str::to_owned)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn open_diagnostic_targets_one_check_or_original_output_line() -> Result<()> {
        let request = |kind: &str, extra: &[&str]| {
            parse(
                [
                    "--window",
                    "7",
                    "--kind",
                    kind,
                    "--file",
                    "triage report.json",
                ]
                .into_iter()
                .chain(extra.iter().copied())
                .map(str::to_owned),
            )
        };
        let kind = "triage-report";
        let plain = serde_json::to_value(request(kind, &[])?)?;
        assert!(plain.get("check").is_none() && plain.get("stream").is_none());
        assert!(matches!(
            serde_json::from_value::<Request>(plain)?,
            Request::OpenDiagnostic {
                check: None,
                stream: None,
                ..
            }
        ));
        let sample = serde_json::to_value(request(kind, &["--check", "pidstat"])?)?;
        assert_eq!(sample["check"], "pidstat");
        assert!(sample.get("line").is_none() && sample.get("stream").is_none());
        let stdout =
            serde_json::to_value(request(kind, &["--line", "161", "--check", "pidstat"])?)?;
        assert_eq!(stdout["line"], 161);
        assert!(stdout.get("stream").is_none());
        let stderr = serde_json::to_value(request(
            kind,
            &["--stream", "stderr", "--check", "vmstat", "--line", "3"],
        )?)?;
        assert_eq!(stderr["stream"], "stderr");
        assert!(matches!(
            serde_json::from_value::<Request>(stderr)?,
            Request::OpenDiagnostic {
                check: Some(check), stream: Some(stream), line: Some(line), ..
            } if check == "vmstat" && stream == "stderr" && line.get() == 3
        ));
        for extra in [
            &["--line", "1"][..],
            &["--stream", "stderr"],
            &["--check", "missing"],
            &["--check", "top", "--check", "top"],
            &["--check", "top", "--line", "0"],
            &["--check", "top", "--stream", "stdout"],
            &["--check", "top", "--line", "1", "--stream", "both"],
            &[
                "--check", "top", "--line", "1", "--stream", "stdout", "--stream", "stderr",
            ],
            &["--check", "top", "--file", "extra.json"],
            &["--check", "top", "--compare-with", "after.json"],
            &["--check", "top", "--before-report", "report.json"],
            &["--check", "top", "--side", "before"],
            &["--check", "top", "--at-time", "2026-11-01T09:20:00Z"],
        ] {
            assert!(request(kind, extra).is_err(), "{extra:?}");
        }
        for other in [
            "health-log",
            "health-log-comparison",
            "triage-batch",
            "triage-comparison-bundle",
        ] {
            assert!(request(other, &["--check", "pidstat"]).is_err());
        }
        assert!(request("health-log", &["--line", "2", "--stream", "stderr"]).is_err());
        Ok(())
    }

    #[test]
    fn open_diagnostic_sends_a_line_only_for_a_single_saved_log() -> Result<()> {
        let request = |args: &[&str]| {
            parse(
                ["--window", "7"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let value = serde_json::to_value(request(&[
            "--kind",
            "health-log",
            "--line",
            "1015",
            "--file",
            "journal.txt",
        ])?)?;
        assert_eq!(value["verb"], "open-diagnostic");
        assert_eq!(value["line"], 1015);
        for args in [
            &[
                "--kind",
                "health-history",
                "--file",
                "history.json",
                "--line",
                "1",
            ][..],
            &[
                "--kind",
                "health-log",
                "--file",
                "journal.txt",
                "--line",
                "0",
            ],
            &[
                "--kind",
                "health-log",
                "--file",
                "before.txt",
                "--compare-with",
                "after.txt",
                "--line",
                "1",
            ],
            &[
                "--kind",
                "health-log",
                "--file",
                "before.txt",
                "--file",
                "after.txt",
                "--line",
                "1",
            ],
            &[
                "--kind",
                "health-log",
                "--file",
                "journal.txt",
                "--line",
                "1",
                "--line",
                "2",
            ],
        ] {
            assert!(request(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn open_diagnostic_targets_one_member_of_a_saved_comparison() -> Result<()> {
        let request = |kind: &str, extra: &[&str]| {
            parse(
                ["--window", "7", "--kind", kind, "--file", "pair.w11log"]
                    .into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
            )
        };
        let kind = "health-log-comparison";
        let plain = serde_json::to_value(request(kind, &[])?)?;
        assert!(plain.get("side").is_none());
        let mut line = serde_json::to_value(request(kind, &["--side", "after", "--line", "4"])?)?;
        assert_eq!(line["side"], "after");
        assert_eq!(line["line"], 4);
        assert!(matches!(
            serde_json::from_value::<Request>(line.clone())?,
            Request::OpenDiagnostic {
                side: Some(w11term::ssh::health::log_snapshot::archive::Side::After),
                ..
            }
        ));
        line["side"] = "invalid".into();
        assert!(serde_json::from_value::<Request>(line).is_err());
        let time = serde_json::to_value(request(
            kind,
            &["--at-time", "2026-11-01T01:20:00-08:00", "--side", "before"],
        )?)?;
        assert_eq!(time["side"], "before");
        assert_eq!(time["at_time"], "2026-11-01T09:20:00Z");
        assert!(request("health-log", &["--side", "before"]).is_err());
        assert!(request(kind, &["--side", "after"]).is_ok());
        for args in [
            &["--line", "4"][..],
            &["--side", "unknown"],
            &["--side", "after", "--side", "before"],
            &["--side", "before", "--file", "extra.w11log"],
            &["--side", "after", "--compare-with", "extra.txt"],
            &[
                "--side",
                "before",
                "--line",
                "1",
                "--at-time",
                "2026-11-01T09:20:00Z",
            ],
        ] {
            assert!(request(kind, args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn open_diagnostic_sends_an_unambiguous_time_for_one_saved_log() -> Result<()> {
        let request = |args: &[&str]| {
            parse(
                [
                    "--window",
                    "7",
                    "--kind",
                    "health-log",
                    "--file",
                    "journal.txt",
                ]
                .into_iter()
                .chain(args.iter().copied())
                .map(str::to_owned),
            )
        };
        let time = "2026-11-01 01:30:00 -08:00";
        let value = serde_json::to_value(request(&["--at-time", time])?)?;
        assert_eq!(value["verb"], "open-diagnostic");
        assert_eq!(value["at_time"], "2026-11-01T09:30:00Z");
        assert!(value.get("line").is_none());
        for args in [
            &["--at-time", "tomorrow"][..],
            &["--at-time", time, "--line", "1"],
            &["--at-time", time, "--at-time", time],
            &["--at-time", time, "--file", "other.txt"],
            &["--at-time", time, "--compare-with", "other.txt"],
        ] {
            assert!(request(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn serializes_report_paths_for_the_requested_syscall_comparison() {
        let request = parse(
            [
                "--window",
                "7",
                "--kind",
                "syscall-trace",
                "--file",
                "working.strace",
                "--working-report",
                "working report.json",
                "--compare-with",
                "failing.strace",
                "--failing-report",
                "failing report.json",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        let wire = serde_json::to_value(request).unwrap();
        assert_eq!(
            wire["working_report"],
            serde_json::json!(path::absolute("working report.json").unwrap())
        );
        assert_eq!(
            wire["failing_report"],
            serde_json::json!(path::absolute("failing report.json").unwrap())
        );
    }

    #[test]
    fn serializes_cpu_reports_and_keeps_syscall_report_fields_separate() {
        let request = parse(
            [
                "--window",
                "7",
                "--kind",
                "cpu-profile",
                "--file",
                "before.folded",
                "--compare-with",
                "after.folded",
                "--before-report",
                "before cpu.json",
                "--after-report",
                "after cpu.json",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        let wire = serde_json::to_value(request).unwrap();
        for (field, file) in [
            ("before_report", "before cpu.json"),
            ("after_report", "after cpu.json"),
        ] {
            assert_eq!(
                wire[field],
                serde_json::json!(path::absolute(file).unwrap())
            );
        }
        assert!(wire.get("working_report").is_none());
        assert!(wire.get("failing_report").is_none());
    }

    #[test]
    fn preserves_split_trace_paths_and_targets_a_specific_window() {
        let invocation = super::super::parse_invocation(
            [
                "--pid",
                "4",
                "open-diagnostic",
                "--kind",
                "syscall-trace",
                "--window",
                "7",
                "--file",
                "on host.12",
                "--file",
                "on host.13",
                "--compare-with",
                "after.15",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        let Request::OpenDiagnostic {
            window_id,
            artifact,
            check: None,
            stream: None,
            side: None,
            line: None,
            at_time: None,
            compare_with,
            working_report: None,
            failing_report: None,
            before_report: None,
            after_report: None,
        } = invocation.request
        else {
            panic!("Expected an open-diagnostic request");
        };
        assert_eq!(invocation.pid, Some(4));
        assert_eq!(window_id, 7);
        assert_eq!(artifact.kind, Kind::SyscallTrace);
        assert_eq!(
            artifact.paths,
            ["on host.12", "on host.13"].map(|name| path::absolute(name).unwrap())
        );
        assert_eq!(compare_with, [path::absolute("after.15").unwrap()]);
    }
}
