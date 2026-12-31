use super::*;
use std::num::NonZeroU64;
use w11term::command_timing::RunChoice;
use w11term::control::{CommandOutputComparison, CommandOutputReference};
use w11term::sftp::PaneTextSide;

pub(super) const VERB: &str = "compare-command-output";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-command-output --pane ID --connection-generation N --id ID ",
    "(--previous | --previous-success | --against-run nearest-median|fastest|slowest | --against-id ID [--against-pane ID --against-connection-generation N] | --against-comparison PATH --side before|after | --against-file PATH [--expect-exit-code N]) ",
    "[--ignore-line-endings] [--ignore-timestamps] [--output-only] [--save-comparison PATH] [--require-match] [--max-duration-increase-ms N]\n",
    "Use --against-run to choose an earlier timed success for the same command and directory. Ties use the newest capture.\n",
    "A duration limit implies --require-match. Missing timing exits 1. A change beyond the inclusive limit exits 2.\n",
    "Compare retained or saved captures without printing their contents. With --require-match a difference exits 2. Use --output-only to ignore exit codes. For a text file choose --output-only or --expect-exit-code N."
);

pub(super) fn duration_limit(input: &str) -> Result<u64> {
    input
        .parse()
        .context("--max-duration-increase-ms requires a nonnegative integer")
}

pub(super) fn timed_exit(result: &serde_json::Value) -> ExitCode {
    match (
        result["duration_check"]["outcome"].as_str(),
        result["matches"].as_bool(),
    ) {
        (Some("passed"), Some(true)) => ExitCode::SUCCESS,
        (Some("passed" | "exceeded"), Some(false)) => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    }
}

pub(super) fn parse(
    mut pid: Option<u32>,
    mut pane: Option<u64>,
    mut args: impl Iterator<Item = String>,
) -> Result<Invocation> {
    let mut id = None;
    let mut generation = None;
    let mut against_pane = None;
    let mut against_generation = None;
    let mut against_id = None;
    let mut reference = None;
    let mut file = None;
    let mut expected_exit_code = None;
    let mut archive = None;
    let mut side = None;
    let mut output_only = false;
    let mut ignore_line_endings = false;
    let mut ignore_timestamps = false;
    let mut save_comparison = None;
    let mut require_match = false;
    let mut max_duration_increase_ms = None;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with("--") && !s.is_empty())
                .with_context(|| format!("{arg} requires a value"))
        };
        let mut positive = || {
            value()?
                .parse::<NonZeroU64>()
                .with_context(|| format!("{arg} requires a positive integer"))
        };
        match arg.as_str() {
            "--pid" if pid.is_none() => pid = Some(u32::try_from(positive()?.get())?),
            "--pane" if pane.is_none() => pane = Some(positive()?.get()),
            "--id" if id.is_none() => id = Some(positive()?),
            "--connection-generation" if generation.is_none() => {
                generation = Some(value()?.parse()?)
            }
            "--against-id" if against_id.is_none() => against_id = Some(positive()?),
            "--against-file" if file.is_none() => file = Some(std::path::absolute(value()?)?),
            "--expect-exit-code" if expected_exit_code.is_none() => {
                expected_exit_code = Some(
                    value()?
                        .parse::<i32>()
                        .context("--expect-exit-code requires an integer")?,
                );
            }
            "--against-comparison" if archive.is_none() => {
                archive = Some(std::path::absolute(value()?)?);
            }
            "--side" if side.is_none() => {
                side = Some(match value()?.as_str() {
                    "before" => PaneTextSide::Before,
                    "after" => PaneTextSide::After,
                    _ => bail!("--side must be before or after"),
                });
            }
            "--output-only" if !output_only => output_only = true,
            "--against-pane" if against_pane.is_none() => against_pane = Some(positive()?),
            "--against-connection-generation" if against_generation.is_none() => {
                against_generation = Some(value()?.parse()?)
            }
            "--against-run" if reference.is_none() => {
                let choice = match value()?.as_str() {
                    "nearest-median" => RunChoice::NearestMedian,
                    "fastest" => RunChoice::Fastest,
                    "slowest" => RunChoice::Slowest,
                    _ => bail!("--against-run requires nearest-median, fastest or slowest"),
                };
                reference = Some(CommandOutputReference::TimedRun { choice });
            }
            "--previous" if reference.is_none() => {
                reference = Some(CommandOutputReference::Previous)
            }
            "--previous-success" if reference.is_none() => {
                reference = Some(CommandOutputReference::PreviousSuccess)
            }
            "--ignore-line-endings" if !ignore_line_endings => ignore_line_endings = true,
            "--ignore-timestamps" if !ignore_timestamps => ignore_timestamps = true,
            "--save-comparison" if save_comparison.is_none() => {
                save_comparison = Some(std::path::absolute(value()?)?);
            }
            "--require-match" if !require_match => require_match = true,
            "--max-duration-increase-ms" if max_duration_increase_ms.is_none() => {
                max_duration_increase_ms = Some(duration_limit(&value()?)?);
            }
            _ => bail!("unexpected or repeated {VERB} option {arg}"),
        }
    }
    let pane = pane
        .and_then(NonZeroU64::new)
        .context("provide a positive --pane ID")?;
    let id = id.context("--id is required")?;
    let connection_generation =
        generation.context("--connection-generation is required (from list-commands)")?;
    ensure!(
        archive.is_some() || side.is_none(),
        "--side requires --against-comparison"
    );
    ensure!(
        file.is_some() || expected_exit_code.is_none(),
        "--expect-exit-code requires --against-file"
    );
    let choices = [
        reference.is_some(),
        archive.is_some(),
        file.is_some(),
        against_id.is_some(),
    ];
    ensure!(
        choices.into_iter().filter(|selected| *selected).count() == 1,
        "choose one of --previous, --previous-success, --against-run, --against-id, --against-comparison or --against-file"
    );
    ensure!(
        against_id.is_some() || (against_pane.is_none() && against_generation.is_none()),
        "--against-pane and --against-connection-generation require --against-id"
    );
    let against = if let Some(path) = file {
        ensure!(
            max_duration_increase_ms.is_none(),
            "A local text file has no command duration"
        );
        ensure!(
            output_only != expected_exit_code.is_some(),
            "For a file reference choose either --output-only or --expect-exit-code"
        );
        CommandOutputReference::File {
            path,
            expected_exit_code,
        }
    } else if let Some(path) = archive {
        CommandOutputReference::Comparison {
            path,
            side: side.context("--against-comparison requires --side before or after")?,
        }
    } else if let Some(other) = against_id {
        let (target, login) = match (against_pane, against_generation) {
            (None, None) => (pane, connection_generation),
            (Some(target), Some(login)) => (target, login),
            _ => bail!("provide both --against-pane and --against-connection-generation"),
        };
        ensure!(
            target != pane || other != id,
            "choose two different captures"
        );
        CommandOutputReference::Capture {
            pane: target,
            connection_generation: login,
            id: other,
        }
    } else {
        reference.context("Choose a reference")?
    };
    let mut invocation = Invocation::new(
        pid,
        Request::CompareCommandOutput(CommandOutputComparison {
            pane,
            id,
            connection_generation,
            against,
            ignore_line_endings,
            ignore_timestamps,
            output_only,
            max_duration_increase_ms,
            save_comparison,
        }),
    );
    invocation.success_check = if max_duration_increase_ms.is_some() {
        Some(SuccessCheck::TimedTextMatch)
    } else {
        require_match.then_some(SuccessCheck::TextMatch)
    };
    Ok(invocation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tail: &str) -> Result<Invocation> {
        parse_invocation(
            format!("--pane 7 {VERB} --id 9 --connection-generation 0 {tail}")
                .split_whitespace()
                .map(String::from),
        )
    }

    #[test]
    fn command_run_reference_requires_one_named_statistic() {
        for choice in ["nearest-median", "fastest", "slowest"] {
            let invocation = call(&format!(
                "--against-run {choice} --max-duration-increase-ms 5"
            ))
            .unwrap();
            assert_eq!(invocation.success_check, Some(SuccessCheck::TimedTextMatch));
            let request = serde_json::to_value(invocation.request).unwrap();
            assert_eq!(
                request["against"],
                serde_json::json!({"kind":"timed-run","choice":choice})
            );
            assert!(serde_json::from_value::<Request>(request).is_ok());
        }
        for tail in [
            "--against-run",
            "--against-run average",
            "--against-run fastest --against-run slowest",
            "--previous --against-run slowest",
            "--against-run nearest-median --previous-success",
            "--against-run fastest --against-id 1",
            "--against-run fastest --against-comparison x --side before",
            "--against-run slowest --against-file x --output-only",
            "--against-run fastest --against-pane 3",
        ] {
            assert!(call(tail).is_err(), "{tail}");
        }
    }

    #[test]
    fn command_time_limit_is_explicit_and_requires_a_checked_reply() {
        let ordinary = call("--previous").unwrap();
        assert!(
            serde_json::to_value(ordinary.request)
                .unwrap()
                .get("max_duration_increase_ms")
                .is_none()
        );
        let timed =
            call("--previous --max-duration-increase-ms 0 --require-match --output-only").unwrap();
        assert_eq!(timed.success_check, Some(SuccessCheck::TimedTextMatch));
        let value = serde_json::to_value(timed.request).unwrap();
        assert_eq!(value["max_duration_increase_ms"], 0);
        assert!(serde_json::from_value::<Request>(value).is_ok());
        for tail in [
            "--previous --max-duration-increase-ms",
            "--previous --max-duration-increase-ms -1",
            "--previous --max-duration-increase-ms 1.5",
            "--previous --max-duration-increase-ms 18446744073709551616",
            "--previous --max-duration-increase-ms 3 --max-duration-increase-ms 6",
            "--against-file x --output-only --max-duration-increase-ms 0",
        ] {
            assert!(call(tail).is_err(), "{tail}");
        }
        let reply = Reply::from_result(Ok(serde_json::json!({"matches":true})));
        assert_eq!(
            cli_exit_code(&reply, timed.success_check),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn leading_timestamps_are_opt_in_and_independent_of_endings() {
        let call_value = |tail: &str| serde_json::to_value(call(tail).unwrap().request).unwrap();
        assert!(call_value("--previous").get("ignore_timestamps").is_none());
        let flags = call_value("--previous-success --ignore-timestamps --ignore-line-endings");
        assert_eq!(flags["ignore_timestamps"], true);
        assert_eq!(flags["ignore_line_endings"], true);
        assert!(call("--previous --ignore-timestamps --ignore-timestamps").is_err());
    }

    #[test]
    fn file_requires_one_explicit_exit_policy() {
        let invocation =
            call("--expect-exit-code -1 --against-file expected.txt --require-match").unwrap();
        assert_eq!(invocation.success_check, Some(SuccessCheck::TextMatch));
        let value = serde_json::to_value(invocation.request).unwrap();
        assert_eq!(value["against"]["kind"], "file");
        assert_eq!(value["against"]["expected_exit_code"], -1);
        assert!(std::path::Path::new(value["against"]["path"].as_str().unwrap()).is_absolute());
        assert!(call("--against-file expected.txt --output-only").is_ok());
        for args in [
            "--against-file x",
            "--against-file x --expect-exit-code 0 --output-only",
            "--against-file x --expect-exit-code bad",
            "--against-file x --expect-exit-code 1 --expect-exit-code 2",
            "--against-file x --output-only --against-file y",
            "--against-file x --output-only --previous",
            "--against-file x --output-only --against-pane 2",
            "--against-file x --output-only --side after",
            "--against-file x --output-only --against-comparison y --side before",
            "--previous --expect-exit-code 0",
        ] {
            assert!(call(args).is_err(), "{args}");
        }
    }

    #[test]
    fn chooses_one_baseline_and_preserves_both_generations() {
        let invocation = call(
            "--against-id 9 --against-pane 2 --against-connection-generation 8 --require-match",
        )
        .unwrap();
        assert_eq!(invocation.success_check, Some(SuccessCheck::TextMatch));
        let value = serde_json::to_value(invocation.request).unwrap();
        assert_eq!(value["connection_generation"], 0);
        assert!(value.get("save_comparison").is_none());
        let save = call("--previous --save-comparison check.w11diff").unwrap();
        let Request::CompareCommandOutput(query) = save.request else {
            panic!()
        };
        assert!(query.save_comparison.unwrap().is_absolute());
        let saved = call("--against-comparison check.w11diff --side before --output-only").unwrap();
        let Request::CompareCommandOutput(query) = saved.request else {
            panic!()
        };
        assert!(query.output_only);
        assert!(
            matches!(query.against, CommandOutputReference::Comparison { path, side: PaneTextSide::Before } if path.is_absolute())
        );
        assert_eq!(
            value["against"],
            serde_json::json!({"kind":"capture","pane":2,"id":9,"connection_generation":8})
        );
        for option in ["--previous", "--previous-success", "--against-id 3"] {
            let invocation = call(option).unwrap();
            assert!(invocation.success_check.is_none());
            let value = serde_json::to_value(invocation.request).unwrap();
            assert!(serde_json::from_value::<Request>(value).is_ok());
        }
        for option in [
            "",
            "--previous --previous-success",
            "--against-id 9",
            "--against-id 0",
            "--against-id 4 --previous",
            "--against-id 4 --against-pane 2",
            "--against-id 4 --against-connection-generation 0",
            "--previous --pane 2",
            "--previous --id 4",
            "--previous --connection-generation 1",
            "--previous --require-match --require-match",
            "--previous --save-comparison",
            "--previous --save-comparison x --save-comparison y",
            "--previous --side after",
            "--against-comparison check.w11diff",
            "--against-comparison check.w11diff --side first",
            "--against-comparison x --side before --side after",
            "--against-comparison x --side after --against-id 4",
            "--against-comparison x --side before --previous",
            "--previous --output-only --output-only",
        ] {
            assert!(call(option).is_err(), "{option}");
        }
    }
}
