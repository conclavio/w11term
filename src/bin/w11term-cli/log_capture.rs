use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, TimeDelta, Utc};
use std::{collections::HashSet, num::NonZeroU64, path};
use w11term::{
    control::{Request, WaitForDockerEvent, WaitForSshLog, WatchJournalComparison},
    ssh::health::{
        InvocationId, JournalSeverity, LogRange, ServiceUnit,
        group::watch::JournalWindow,
        log_snapshot::capture::{Bounds, JournalChoice, Options, Source},
        parse_log_time,
    },
};

pub(super) const VERB: &str = "ssh-health-log";
pub(super) const WAIT_DOCKER_VERB: &str = "wait-for-docker-event";
pub(super) const WAIT_DOCKER_HELP: &str = concat!(
    "w11term-cli [--pid PID] wait-for-docker-event --pane ID [--connection-generation N] ",
    "[--filter QUERY] [--timeout SECONDS]\n",
    "Wait for the first new Docker event matching the activity filter, e.g. 'service:web exit:nonzero'. ",
    "Default timeout is 30 seconds. Omit the filter for any new event."
);
pub(super) const WAIT_VERB: &str = "wait-for-ssh-log";
pub(super) const WAIT_HELP: &str = concat!(
    "w11term-cli [--pid PID] wait-for-ssh-log --pane ID [--connection-generation N] ",
    "[--journal | --kernel | --service UNIT | --timer UNIT | --container FULL_ID] ",
    "[--severity all|notice|warning|error|critical] [--invocation ID] ",
    "[--regex] [--match-case] [--whole-word] [--original-timestamps] [--timeout SECONDS] [--output-file PATH] [--] PATTERN\n",
    "Wait for a new log line, excluding existing entries. The default timeout is 30 seconds."
);
pub(super) const OOM_VERB: &str = "ssh-health-oom-log";
pub(super) const OOM_HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-health-oom-log --pane ID --history PATH --output-file PATH ",
    "[--connection-generation N] [--seconds-before-latest N] [--original-timestamps]\n",
    "Capture the kernel journal for the most recent recorded OOM increase or a selected history bucket."
);
pub(super) const SERVICE_RUNS_VERB: &str = "ssh-health-service-runs";
pub(super) const SERVICE_RUNS_HELP: &str = "w11term-cli [--pid PID] ssh-health-service-runs --pane ID --service UNIT [--connection-generation N]";
pub(super) const COMPARE_SERVICE_RUNS_VERB: &str = "compare-ssh-service-runs";
pub(super) const COMPARE_WATCH_JOURNALS_VERB: &str = "compare-ssh-watch-journals";
pub(super) const COMPARE_WATCH_JOURNALS_HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-ssh-watch-journals --pane ID (--watch-comparison PATH | --watch PATH) ",
    "--before-round N --after-round N --output-file PATH ",
    "[--connection-generation N] [--after-pane ID] [--after-connection-generation N] ",
    "[--window DURATION] [--journal | --kernel | --service UNIT | --timer UNIT] ",
    "[--severity all|notice|warning|error|critical] [--include-source-watches]\n",
    "Center each journal window on its recorded round completion. The default is 5m. ",
    "Use --include-source-watches to make the saved comparison self-contained."
);
pub(super) const COMPARE_SERVICE_RUNS_HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-ssh-service-runs --pane ID --service UNIT ",
    "--before ID --after ID --output-file PATH ",
    "[--severity all|notice|warning|error|critical] [--connection-generation N] ",
    "[--after-pane ID] [--after-service UNIT] [--after-connection-generation N] ",
    "[--first DURATION | [--before-from TIME --before-until TIME] ",
    "[--after-from TIME --after-until TIME]]\n",
    "--first uses each run's first listed journal second and a duration such as 30s or 1m."
);

#[derive(Default)]
struct WindowArgs {
    from: Option<String>,
    until: Option<String>,
}

impl WindowArgs {
    fn resolve(self, side: &str) -> Result<Option<Bounds>> {
        match (self.from, self.until) {
            (None, None) => Ok(None),
            (Some(from), Some(until)) => {
                Bounds::parse(&from, &until).map(Some).with_context(|| {
                    format!("Invalid capture window for --{side}-from and --{side}-until")
                })
            }
            _ => bail!("Specify both --{side}-from and --{side}-until"),
        }
    }
}
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-health-log --pane ID --output-file PATH ",
    "[--connection-generation N] [--journal | --kernel | --service UNIT | --timer UNIT | --container FULL_ID] ",
    "[--invocation ID] [--severity all|notice|warning|error|critical] [--boot BOOT_ID] ",
    "[--from TIME --before TIME | --around TIME [--window DURATION] | --last DURATION | --today | --command-id ID] ",
    "[--original-timestamps]\n",
    "Use --boot and --severity with --journal, --kernel, --service, or --timer.\n",
    "Use --invocation with --service and a 32-digit hexadecimal invocation ID.\n",
    "Use --around for a five-minute capture centered on a timestamp. --window sets the total duration.\n",
    "Use an elapsed duration such as 15m, 2h, or 1d."
);

pub(super) fn parse_service_runs(
    verb: &str,
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let compare = verb == COMPARE_SERVICE_RUNS_VERB;
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut unit = None;
    let mut connection_generation = None;
    let mut before = None;
    let mut after = None;
    let mut before_window = WindowArgs::default();
    let mut after_window = WindowArgs::default();
    let mut first_seconds = None;
    let mut after_pane = None::<NonZeroU64>;
    let mut after_connection_generation = None;
    let mut after_unit = None;
    let mut output_file = None;
    let mut severity = JournalSeverity::All;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "specify --pane only once");
                pane = Some(value()?.parse().context("invalid --pane")?);
            }
            "--service" => unit = Some(value()?),
            "--connection-generation" => {
                connection_generation =
                    Some(value()?.parse().context("invalid connection generation")?);
            }
            "--before" if compare => before = Some(value()?),
            "--after" if compare => after = Some(value()?),
            "--before-from" if compare => before_window.from = Some(value()?),
            "--before-until" if compare => before_window.until = Some(value()?),
            "--after-from" if compare => after_window.from = Some(value()?),
            "--after-until" if compare => after_window.until = Some(value()?),
            "--first" if compare => {
                first_seconds = NonZeroU64::new(duration(&value()?, &flag)?.num_seconds() as u64);
            }
            "--after-pane" if compare => {
                after_pane = Some(value()?.parse().context("invalid --after-pane")?);
            }
            "--after-connection-generation" if compare => {
                after_connection_generation = Some(
                    value()?
                        .parse()
                        .context("invalid After connection generation")?,
                );
            }
            "--after-service" if compare => after_unit = Some(value()?),
            "--output-file" if compare => output_file = Some(path::absolute(value()?)?),
            "--severity" if compare => severity = parse_severity(value()?)?,
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("provide a positive --pane ID")?;
    let unit = unit.context("--service UNIT is required")?;
    let before_unit = ServiceUnit::parse_instance(&unit)?;
    if !compare {
        return Ok(Request::SshHealthServiceRuns {
            pane,
            connection_generation,
            unit,
        });
    }
    let before = before.context("--before ID is required")?;
    let after = after.context("--after ID is required")?;
    let before_range = before_window.resolve("before")?;
    let after_range = after_window.resolve("after")?;
    ensure!(
        first_seconds.is_none() || (before_range.is_none() && after_range.is_none()),
        "--first cannot be combined with explicit capture windows"
    );
    let after_service = after_unit
        .as_deref()
        .map(ServiceUnit::parse_instance)
        .transpose()
        .context("Invalid --after-service")?;
    let same_source = after_pane.is_none_or(|other| other.get() == pane)
        && after_service.is_none_or(|other| other == before_unit)
        && before_range == after_range;
    InvocationId::parse_pair([&before, &after], same_source)?;
    Ok(Request::CompareSshServiceRuns {
        pane,
        connection_generation,
        unit,
        before,
        after,
        before_range,
        after_range,
        first_seconds,
        after_pane,
        after_connection_generation,
        after_unit,
        severity,
        output_file: output_file.context("--output-file PATH is required")?,
    })
}

fn parse_severity(value: String) -> Result<JournalSeverity> {
    serde_json::from_value(value.into())
        .context("--severity requires all, notice, warning, error, or critical")
}

pub(super) fn parse_watch_journals(
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut generation = None;
    let mut after_pane = None::<NonZeroU64>;
    let mut after_generation = None;
    let mut comparison = None;
    let mut watch = None;
    let mut before_round = None;
    let mut after_round = None;
    let mut window_seconds = JournalWindow::default();
    let mut output_file = None;
    let mut source = None;
    let mut severity = JournalSeverity::All;
    let mut include_source_watches = false;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(value()?.parse().context("Invalid --pane ID")?);
            }
            "--connection-generation" => {
                generation = Some(value()?.parse().context("Invalid connection generation")?);
            }
            "--after-pane" => {
                after_pane = Some(value()?.parse().context("Invalid --after-pane ID")?);
            }
            "--after-connection-generation" => {
                after_generation = Some(
                    value()?
                        .parse()
                        .context("Invalid After connection generation")?,
                );
            }
            "--watch-comparison" => comparison = Some(path::absolute(value()?)?),
            "--watch" => watch = Some(path::absolute(value()?)?),
            "--output-file" => output_file = Some(path::absolute(value()?)?),
            "--before-round" => {
                before_round = Some(value()?.parse().context("Invalid Before round number")?);
            }
            "--after-round" => {
                after_round = Some(value()?.parse().context("Invalid After round number")?);
            }
            "--window" => {
                let seconds = duration(&value()?, &flag)?.num_seconds();
                window_seconds = JournalWindow::try_from(u64::try_from(seconds)?)?;
            }
            "--journal" | "--kernel" | "--service" | "--timer" => {
                ensure!(source.is_none(), "Choose one SSH journal source");
                source = Some(match flag.as_str() {
                    "--journal" => JournalChoice::System,
                    "--kernel" => JournalChoice::Kernel,
                    "--timer" => JournalChoice::Timer { unit: value()? },
                    _ => JournalChoice::Service { unit: value()? },
                });
            }
            "--severity" => severity = parse_severity(value()?)?,
            "--include-source-watches" => include_source_watches = true,
            _ => bail!("Unknown option {flag} for {COMPARE_WATCH_JOURNALS_VERB}"),
        }
    }
    let source = source.unwrap_or(JournalChoice::System);
    source.options(severity, None, None).validate()?;
    ensure!(
        comparison.is_some() != watch.is_some(),
        "Specify either --watch PATH or --watch-comparison PATH"
    );
    let before_round = before_round.context("Specify --before-round N")?;
    let after_round = after_round.context("Specify --after-round N")?;
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("Provide a positive --pane ID")?;
    ensure!(
        watch.is_none()
            || before_round != after_round
            || after_pane.is_some_and(|other| other.get() != pane),
        "Choose two distinct rounds or provide a different After SSH pane"
    );
    Ok(Request::CompareSshWatchJournals(WatchJournalComparison {
        pane,
        connection_generation: generation,
        after_pane,
        after_connection_generation: after_generation,
        watch_comparison: comparison,
        watch,
        before_round,
        after_round,
        window_seconds,
        source,
        severity,
        include_source_watches,
        output_file: output_file.context("Specify --output-file PATH")?,
    }))
}

pub(super) fn parse_oom(
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut generation = None;
    let mut history_file = None;
    let mut output_file = None;
    let mut interval_age = None;
    let mut original_timestamps = false;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(value()?.parse().context("Invalid --pane ID")?);
            }
            "--connection-generation" => {
                generation = Some(
                    value()?
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                );
            }
            "--history" => history_file = Some(path::absolute(value()?)?),
            "--output-file" => output_file = Some(path::absolute(value()?)?),
            "--seconds-before-latest" => {
                interval_age = Some(
                    value()?
                        .parse()
                        .context("--seconds-before-latest requires a nonnegative integer")?,
                );
            }
            "--original-timestamps" => original_timestamps = true,
            _ => bail!("Unknown option {flag} for {OOM_VERB}"),
        }
    }
    Ok(Request::SshHealthOomLog {
        pane: pane
            .filter(|&pane| pane != 0)
            .context("Provide a positive --pane ID")?,
        connection_generation: generation,
        history_file: history_file.context("Specify --history PATH for the SSH Health history")?,
        seconds_before_latest_interval: interval_age,
        original_timestamps,
        output_file: output_file.context("Specify --output-file for the SSH log snapshot")?,
    })
}

pub(super) fn parse(args: impl Iterator<Item = String>, pane: Option<u64>) -> Result<Request> {
    parse_log(args, pane, false)
}

pub(super) fn parse_docker_wait(
    mut args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut seen = HashSet::new();
    let mut connection_generation = None;
    let mut filter = String::new();
    let mut timeout_seconds = 30;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next()
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(
                    value()?
                        .parse()
                        .context("--pane requires a positive integer")?,
                );
            }
            "--connection-generation" => {
                connection_generation = Some(
                    value()?
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                )
            }
            "--filter" => filter = value()?,
            "--timeout" => {
                timeout_seconds = value()?.parse().context("--timeout requires seconds")?
            }
            _ => bail!("Unknown option {flag} for {WAIT_DOCKER_VERB}"),
        }
    }
    let request = WaitForDockerEvent {
        pane: pane.context("Provide --pane ID")?,
        connection_generation,
        filter,
        timeout_seconds,
    };
    request.validate()?;
    Ok(Request::WaitForDockerEvent(request))
}

pub(super) fn parse_wait(args: impl Iterator<Item = String>, pane: Option<u64>) -> Result<Request> {
    parse_log(args, pane, true)
}

fn parse_log(
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
    wait: bool,
) -> Result<Request> {
    let mut regex = false;
    let mut match_case = false;
    let mut whole_word = false;
    let mut timeout_seconds = 30;
    let mut pattern = None;
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut generation = None;
    let mut output_file = None;
    let mut source = None;
    let mut invocation = None;
    let mut severity = None;
    let mut boot = None;
    let mut from = None;
    let mut before = None;
    let mut last = None;
    let mut around = None;
    let mut window = None;
    let mut today = false;
    let mut command_id = None;
    let mut original_timestamps = false;
    while let Some(flag) = args.next() {
        if wait && (flag == "--" || !flag.starts_with('-')) {
            pattern = Some(if flag == "--" {
                args.next().context("Expected a pattern after --")?
            } else {
                flag
            });
            ensure!(
                args.next().is_none(),
                "Provide a single pattern after all options"
            );
            break;
        }
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(value()?.parse()?);
            }
            "--connection-generation" => {
                generation = Some(
                    value()?
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                );
            }
            "--output-file" => output_file = Some(path::absolute(value()?)?),
            "--regex" if wait => regex = true,
            "--match-case" if wait => match_case = true,
            "--whole-word" if wait => whole_word = true,
            "--timeout" if wait => {
                timeout_seconds = value()?.parse().context("--timeout requires seconds")?
            }
            "--journal" | "--kernel" | "--service" | "--timer" | "--container" => {
                ensure!(source.is_none(), "Choose one SSH log source");
                source = Some(match flag.as_str() {
                    "--service" => Source::Service {
                        unit: value()?,
                        invocation: None,
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                    "--timer" => Source::Timer {
                        unit: value()?,
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                    "--container" => Source::Container { id: value()? },
                    "--kernel" => Source::Kernel {
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                    _ => Source::Journal {
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                });
            }
            "--invocation" => invocation = Some(value()?),
            "--severity" => severity = Some(parse_severity(value()?)?),
            "--boot" => boot = Some(value()?),
            "--from" => from = Some(value()?),
            "--before" => before = Some(value()?),
            "--last" => last = Some(duration(&value()?, &flag)?),
            "--around" => around = Some(value()?),
            "--window" => window = Some(duration(&value()?, &flag)?),
            "--today" => today = true,
            "--command-id" => {
                command_id = Some(
                    value()?
                        .parse()
                        .context("--command-id requires a positive integer")?,
                );
            }
            "--original-timestamps" => original_timestamps = true,
            _ => bail!(
                "Unknown option {flag} for {}",
                if wait { WAIT_VERB } else { VERB }
            ),
        }
    }
    ensure!(
        invocation.is_none() || matches!(&source, Some(Source::Service { .. })),
        "--invocation requires --service UNIT"
    );
    let source = match source {
        None | Some(Source::Journal { .. }) => Source::Journal {
            severity: severity.unwrap_or_default(),
            boot,
        },
        Some(Source::Kernel { .. }) => Source::Kernel {
            severity: severity.unwrap_or_default(),
            boot,
        },
        Some(Source::Service { unit, .. }) => Source::Service {
            unit,
            invocation,
            severity: severity.unwrap_or_default(),
            boot,
        },
        Some(Source::Timer { unit, .. }) => Source::Timer {
            unit,
            severity: severity.unwrap_or_default(),
            boot,
        },
        Some(source @ Source::Container { .. }) => {
            ensure!(severity.is_none(), "--severity requires a journal source");
            ensure!(boot.is_none(), "--boot requires a journal source");
            source
        }
    };
    if wait {
        ensure!(
            from.is_none()
                && before.is_none()
                && last.is_none()
                && !today
                && command_id.is_none()
                && around.is_none()
                && window.is_none(),
            "A live log wait cannot select a historical range or command"
        );
        let request = WaitForSshLog {
            output_file,
            pane: pane.context("Specify --pane ID")?,
            connection_generation: generation,
            source,
            pattern: pattern.context("Specify a log pattern")?,
            regex,
            match_case,
            whole_word,
            original_timestamps,
            timeout_seconds,
        };
        request.validate()?;
        return Ok(Request::WaitForSshLog(request));
    }
    ensure!(
        window.is_none() || around.is_some(),
        "--window requires --around TIME"
    );
    let range = match (from, before, last, today, around) {
        (None, None, None, false, None) => None,
        (None, None, Some(duration), false, None) => {
            Some(LogRange::last(Utc::now(), duration)?.into())
        }
        (None, None, None, true, None) => Some(LogRange::today(Utc::now(), &Local)?.into()),
        (Some(from), Some(before), None, false, None) => Some(Bounds::parse(&from, &before)?),
        (None, None, None, false, Some(time)) => {
            let center = parse_log_time(&time, &Local).context("Invalid --around timestamp")?;
            let range = match window {
                Some(width) => LogRange::centered_on(center, u64::try_from(width.num_seconds())?),
                None => LogRange::around_sample(center),
            }
            .context("The window around this timestamp falls outside supported dates")?;
            Some(range.into())
        }
        (_, _, None, false, None) => bail!("Specify --from and --before together"),
        _ => bail!("Choose one of --around, --last, --today, or --from with --before"),
    };
    if command_id.is_some() {
        ensure!(
            generation.is_some(),
            "--command-id requires --connection-generation"
        );
        ensure!(
            range.is_none(),
            "--command-id cannot be combined with a time range"
        );
    }
    let options = Options {
        source,
        range,
        original_timestamps,
    };
    options.validate()?;
    Ok(Request::SshHealthLog {
        pane: pane
            .filter(|&pane| pane != 0)
            .context("Provide a positive --pane ID")?,
        connection_generation: generation,
        command_id,
        options,
        output_file: output_file.context("Specify --output-file for the SSH log snapshot")?,
    })
}

fn duration(value: &str, flag: &str) -> Result<TimeDelta> {
    LogRange::parse_duration(value).with_context(|| {
        format!("{flag} requires a positive whole number followed by s, m, h, or d")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_wait_has_the_same_filters_and_limits_on_the_cli_and_pipe() -> Result<()> {
        let parse = |args: &[&str]| parse_docker_wait(args.iter().map(|v| v.to_string()), Some(9));
        let value = serde_json::to_value(parse(&[
            "--connection-generation",
            "2",
            "--filter",
            "service:web exit:137",
            "--timeout",
            "3600",
        ])?)?;
        assert_eq!(
            value,
            serde_json::json!({
                "verb":"wait-for-docker-event", "pane":9, "connection_generation":2,
                "filter":"service:web exit:137", "timeout_seconds":3600
            })
        );
        let default: Request =
            serde_json::from_value(serde_json::json!({"verb":WAIT_DOCKER_VERB,"pane":9}))?;
        assert_eq!(
            serde_json::to_value(default)?,
            serde_json::to_value(parse(&[])?)?
        );
        for args in [
            &["--filter", "exit:no"][..],
            &["--filter", "id:"],
            &["--timeout", "3601"],
            &["--timeout", "0"],
            &["--filter", " "],
            &["--filter", "a", "--filter", "b"],
            &["--connection-generation", "0"],
            &["--pane", "9"],
            &["--shell"],
            &["--filter"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        assert!(parse(&["--filter", &"x".repeat(4097)]).is_err());
        assert!(parse_docker_wait(std::iter::empty(), None).is_err());
        assert!(parse_docker_wait(std::iter::empty(), Some(0)).is_err());
        Ok(())
    }

    #[test]
    fn live_log_wait_accepts_a_snapshot_destination_and_rejects_historical_ranges() -> Result<()> {
        let parse = |args: &[&str]| parse_wait(args.iter().map(|v| v.to_string()), Some(9));
        let value = serde_json::to_value(parse(&[
            "--service",
            "api.service",
            "--severity",
            "error",
            "--connection-generation",
            "3",
            "--timeout",
            "17",
            "--output-file",
            "matched tail.txt",
            "--regex",
            "--match-case",
            "--whole-word",
            "--original-timestamps",
            "--",
            "--done.*",
        ])?)?;
        assert_eq!(value["verb"], "wait-for-ssh-log");
        assert_eq!(
            value["output_file"],
            serde_json::to_value(path::absolute("matched tail.txt")?)?
        );
        assert_eq!(value["source"]["unit"], "api.service");
        assert_eq!(value["pattern"], "--done.*");
        assert_eq!(value["connection_generation"], 3);
        assert_eq!(value["timeout_seconds"], 17);
        assert_eq!(value["regex"], true);
        assert_eq!(value["match_case"], true);
        assert_eq!(value["whole_word"], true);
        let _: Request = serde_json::from_value(value)?;
        let defaults = serde_json::to_value(parse(&["ready"])?)?;
        assert_eq!(defaults["source"]["kind"], "journal");
        assert!(defaults.get("whole_word").is_none());
        assert!(defaults.get("output_file").is_none());
        assert_eq!(defaults["timeout_seconds"], 30);
        for invalid in [
            &[][..],
            &["--regex", "["],
            &["--timeout", "0", "a"],
            &["--timeout", "3601", "a"],
            &["--kernel", "--service", "a.service", "x"],
            &["--boot", "0123456789abcdef0123456789abcdef", "x"],
            &["--container", "short", "x"],
            &["--last", "1m", "x"],
            &["--around", "2026-07-01T00:05:00Z", "x"],
            &["--window", "10s", "x"],
            &["--command-id", "1", "x"],
            &["one", "two"],
            &["--match-case", "--match-case", "x"],
            &["--whole-word", "--whole-word", "x"],
            &["--service", "a;bad.service", "x"],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
        Ok(())
    }

    #[test]
    fn accepts_only_positive_whole_durations_with_supported_units() {
        for (input, seconds) in [("1s", 1), ("15m", 900), ("2h", 7200), ("1d", 86_400)] {
            assert_eq!(duration(input, "--last").unwrap().num_seconds(), seconds);
        }
        for input in [
            "",
            "0m",
            "-1h",
            "+1s",
            "30",
            "1.5h",
            "2h10m",
            "99999999999999d",
            "é",
        ] {
            assert!(duration(input, "--last").is_err(), "{input:?}");
        }
    }

    #[test]
    fn watch_journals_pin_round_numbers_connection_and_source_on_the_wire() -> Result<()> {
        let base = [
            "--watch-comparison",
            "watch.json",
            "--before-round",
            "2",
            "--after-round",
            "1",
            "--output-file",
            "logs.w11log",
        ];
        let parse = |extra: &[&str]| {
            parse_watch_journals(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(7),
            )
        };
        let request = parse(&[
            "--connection-generation",
            "5",
            "--window",
            "7s",
            "--service",
            "worker@demo.service",
            "--severity",
            "warning",
            "--include-source-watches",
        ])?;
        let wire = serde_json::to_value(request)?;
        assert_eq!(wire["verb"], COMPARE_WATCH_JOURNALS_VERB);
        assert_eq!(wire["pane"], 7);
        assert_eq!(wire["before_round"], 2);
        assert_eq!(wire["after_round"], 1);
        assert_eq!(wire["connection_generation"], 5);
        assert_eq!(wire["window_seconds"], 7);
        assert_eq!(wire["source"]["kind"], "service");
        assert_eq!(wire["source"]["unit"], "worker@demo.service");
        assert_eq!(wire["severity"], "warning");
        assert_eq!(wire["include_source_watches"], true);
        let Request::CompareSshWatchJournals(decoded) = serde_json::from_value(wire)? else {
            panic!("Expected a watch journal comparison request");
        };
        assert!(decoded.watch_comparison.unwrap().is_absolute());
        assert!(decoded.output_file.is_absolute());
        assert_eq!(u64::from(decoded.window_seconds), 7);
        assert!(decoded.include_source_watches);
        let default_wire = serde_json::to_value(parse(&[])?)?;
        assert!(default_wire.get("include_source_watches").is_none());
        let Request::CompareSshWatchJournals(default_request) =
            serde_json::from_value(default_wire)?
        else {
            panic!("Expected a watch journal comparison request");
        };
        assert!(!default_request.include_source_watches);
        assert!(
            serde_json::to_value(parse(&[])?)?
                .get("window_seconds")
                .is_none()
        );
        assert!(parse(&["--kernel", "--journal"]).is_err());
        assert!(parse(&["--include-source-watches", "--include-source-watches"]).is_err());
        assert!(parse(&["--window", "16m"]).is_err());
        assert!(parse(&["--watch", "also-a-watch.json"]).is_err());
        assert!(parse(&["--service", "worker*.service"]).is_err());
        let timer = serde_json::to_value(parse(&[
            "--timer",
            "cache@daily.timer",
            "--severity",
            "warning",
        ])?)?;
        assert_eq!(
            timer["source"],
            serde_json::json!({"kind": "timer", "unit": "cache@daily.timer"})
        );
        assert_eq!(timer["severity"], "warning");
        assert!(parse(&["--timer", "cache@.timer"]).is_err());
        assert!(parse(&["--timer", "cache.timer", "--service", "cache.service"]).is_err());
        assert!(parse(&["--before-round", "0"]).is_err());
        let invalid = base.map(|part| if part == "2" { "0" } else { part });
        assert!(parse_watch_journals(invalid.into_iter().map(str::to_owned), Some(7)).is_err());
        let single = base.map(|part| {
            if part == "--watch-comparison" {
                "--watch"
            } else {
                part
            }
        });
        let wire = serde_json::to_value(parse_watch_journals(
            single.into_iter().map(str::to_owned),
            Some(7),
        )?)?;
        assert!(wire.get("watch").is_some());
        assert!(wire.get("watch_comparison").is_none());
        assert!(wire.get("after_pane").is_none());
        assert!(wire.get("after_connection_generation").is_none());
        let duplicate = single.map(|part| if part == "2" { "1" } else { part });
        let same_round = |extra: &[&str]| {
            parse_watch_journals(
                duplicate
                    .into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(7),
            )
        };
        assert!(same_round(&[]).is_err());
        assert!(same_round(&["--after-pane", "7"]).is_err());
        assert!(same_round(&["--after-pane", "0"]).is_err());
        let wire = serde_json::to_value(same_round(&[
            "--after-pane",
            "8",
            "--after-connection-generation",
            "15",
        ])?)?;
        assert_eq!(wire["after_pane"], 8);
        assert_eq!(wire["after_connection_generation"], 15);
        assert_eq!(wire["before_round"], wire["after_round"]);
        Ok(())
    }

    #[test]
    fn matched_service_run_windows_are_resolved_by_the_connected_instance() -> Result<()> {
        let base = [
            "--service",
            "worker.service",
            "--before",
            "abcdef0123456789abcdef0123456789",
            "--after",
            "0123456789abcdef0123456789abcdef",
            "--output-file",
            "logs.w11log",
        ];
        let parse = |extra: &[&str]| {
            parse_service_runs(
                COMPARE_SERVICE_RUNS_VERB,
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(7),
            )
        };
        let request = serde_json::to_value(parse(&["--first", "5m", "--after-pane", "8"])?)?;
        assert_eq!(request["first_seconds"], 300);
        assert_eq!(request["after_pane"], 8);
        assert!(request.get("before_range").is_none());
        assert!(request.get("after_range").is_none());

        let recent = serde_json::to_value(parse(&[])?)?;
        assert!(recent.get("first_seconds").is_none());
        let conflict = parse(&[
            "--first",
            "1m",
            "--after-from",
            "2026-11-01T08:30:00Z",
            "--after-until",
            "2026-11-01T08:31:00Z",
        ]);
        assert!(
            conflict
                .unwrap_err()
                .to_string()
                .contains("explicit capture windows")
        );
        for extra in [
            &["--first"][..],
            &["--first", "0s"],
            &["--first", "1.5m"],
            &["--first", "1m", "--first", "2m"],
        ] {
            assert!(parse(extra).is_err(), "{extra:?}");
        }
        Ok(())
    }

    #[test]
    fn centered_capture_resolves_offsets_and_window_width_before_sending() -> Result<()> {
        for (stamp, extra, start, before) in [
            (
                "2026-11-01 01:30:00 -07:00",
                &[][..],
                1793521650,
                1793521950,
            ),
            (
                "2026-11-01T01:30:00.900-08:00",
                &["--window", "7s"][..],
                1793525397,
                1793525404,
            ),
            (
                "2026-11-01T08:30:00Z",
                &["--window", "2h"][..],
                1793518200,
                1793525400,
            ),
            ("1970-01-01T00:00:01Z", &["--window", "5s"][..], 0, 4),
        ] {
            let args = ["--output-file", "log.txt", "--kernel", "--around", stamp]
                .into_iter()
                .chain(extra.iter().copied())
                .map(str::to_owned);
            let value = serde_json::to_value(parse(args, Some(7))?)?;
            assert_eq!(value["options"]["source"]["kind"], "kernel");
            assert_eq!(
                value["options"]["range"],
                serde_json::json!({"from": start, "before": before})
            );
            let _: Request = serde_json::from_value(value)?;
        }
        Ok(())
    }

    #[test]
    fn serializes_relative_windows_without_changing_the_pipe_request() -> Result<()> {
        let base = ["--output-file", "log.txt"];
        for (option, expected_seconds) in
            [(vec!["--last", "15m"], Some(900)), (vec!["--today"], None)]
        {
            let earliest = Utc::now().timestamp() + 1;
            let request = parse(base.into_iter().chain(option).map(str::to_owned), Some(7))?;
            let value = serde_json::to_value(request)?;
            let range = &value["options"]["range"];
            let before = range["before"].as_i64().unwrap();
            let from = range["from"].as_i64().unwrap();
            assert!((earliest..=Utc::now().timestamp() + 1).contains(&before));
            if let Some(expected_seconds) = expected_seconds {
                assert_eq!(before - from, expected_seconds);
            } else {
                let local_date = |second| {
                    chrono::DateTime::from_timestamp(second, 0)
                        .unwrap()
                        .with_timezone(&Local)
                        .date_naive()
                };
                assert_eq!(local_date(from), local_date(before - 1));
            }
        }
        Ok(())
    }

    #[test]
    fn parses_timer_snapshots_with_the_standard_journal_filters() -> Result<()> {
        let base = ["--output-file", "timer.txt"];
        let parse_options = |options: &[&str]| {
            parse(
                base.into_iter()
                    .chain(options.iter().copied())
                    .map(str::to_owned),
                Some(7),
            )
        };
        let request = parse_options(&[
            "--timer",
            r"cache@north\x2dwest.timer",
            "--boot",
            "9BAD41F7-3825-4CC5-B7E9-28EBA53A1615",
            "--severity",
            "error",
            "--from",
            "2026-11-01T08:30:00Z",
            "--before",
            "2026-11-01T09:30:00Z",
        ])?;
        let value = serde_json::to_value(request)?;
        assert_eq!(
            value["options"]["source"],
            serde_json::json!({
                "kind": "timer", "unit": r"cache@north\x2dwest.timer",
                "boot": "9BAD41F7-3825-4CC5-B7E9-28EBA53A1615", "severity": "error",
            })
        );
        assert_eq!(
            value["options"]["range"],
            serde_json::json!({
                "from": 1793521800, "before": 1793525400,
            })
        );
        assert!(parse_options(&["--timer", "*.timer"]).is_err());
        assert!(parse_options(&["--timer", "cache.timer", "--journal"]).is_err());
        assert!(
            parse_options(&[
                "--timer",
                "cache.timer",
                "--invocation",
                "abcdef0123456789abcdef0123456789"
            ])
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn serializes_validated_source_and_absolute_bounds() -> Result<()> {
        let request = parse(
            [
                "--pane",
                "8",
                "--connection-generation",
                "7",
                "--output-file",
                "log.txt",
                "--service",
                "worker@demo.service",
                "--invocation",
                "ABCDEF0123456789ABCDEF0123456789",
                "--severity",
                "warning",
                "--boot",
                "9bad41f7-3825-4cc5-b7e9-28eba53a1615",
                "--from",
                "2026-11-01 01:30:00 -07:00",
                "--before",
                "2026-11-01 01:30:00 -08:00",
                "--original-timestamps",
            ]
            .into_iter()
            .map(str::to_owned),
            None,
        )?;
        let value = serde_json::to_value(request)?;
        assert_eq!(value["verb"], "ssh-health-log");
        assert_eq!(value["pane"], 8);
        assert_eq!(value["connection_generation"], 7);
        assert_eq!(value["options"]["source"]["unit"], "worker@demo.service");
        assert_eq!(
            value["options"]["source"]["invocation"],
            "ABCDEF0123456789ABCDEF0123456789",
        );
        assert_eq!(
            value["options"]["source"]["boot"],
            "9bad41f7-3825-4cc5-b7e9-28eba53a1615"
        );
        assert_eq!(value["options"]["source"]["severity"], "warning");
        assert_eq!(value["options"]["original_timestamps"], true);
        let range = &value["options"]["range"];
        assert_eq!(
            range["before"].as_i64().unwrap() - range["from"].as_i64().unwrap(),
            3600
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_sources_and_partial_ranges() {
        let container_id = "a".repeat(64);
        let invocation = "abcdef0123456789abcdef0123456789";
        for extra in [
            vec!["--service", "worker;other.service"],
            vec!["--container", "aabbcc"],
            vec!["--service", "worker@.service"],
            vec!["--journal", "--container", "aabbcc"],
            vec!["--invocation", invocation],
            vec!["--journal", "--invocation", invocation],
            vec!["--kernel", "--invocation", invocation],
            vec!["--journal", "--kernel"],
            vec![
                "--container",
                container_id.as_str(),
                "--invocation",
                invocation,
            ],
            vec!["--service", "worker.service", "--invocation", "latest"],
            vec![
                "--service",
                "worker.service",
                "--invocation",
                "00000000000000000000000000000000",
            ],
            vec![
                "--container",
                container_id.as_str(),
                "--severity",
                "warning",
            ],
            vec!["--service", "worker.service", "--boot", "previous"],
            vec![
                "--container",
                container_id.as_str(),
                "--boot",
                "9bad41f738254cc5b7e928eba53a1615",
            ],
            vec!["--from", "2026-11-01T08:30:00Z"],
            vec!["--today", "--last", "15m"],
            vec!["--window", "5m"],
            vec!["--around", "unknown"],
            vec!["--around", "1969-12-31T23:59:59Z"],
            vec!["--around", "9999-12-31T23:59:59Z"],
            vec!["--around", "2026-07-01T00:05:00Z", "--today"],
            vec!["--around", "2026-07-01T00:05:00Z", "--window", "0s"],
            vec!["--around", "2026-07-01T00:05:00Z", "--last", "5m"],
            vec![
                "--around",
                "2026-07-01T00:05:00Z",
                "--from",
                "2026-07-01T00:00:00Z",
            ],
            vec![
                "--around",
                "2026-07-01T00:05:00Z",
                "--connection-generation",
                "2",
                "--command-id",
                "1",
            ],
            vec!["--today", "--from", "2026-11-01T08:30:00Z"],
            vec!["--last", "15m", "--before", "2026-11-01T08:30:00Z"],
            vec![
                "--command-id",
                "1",
                "--connection-generation",
                "2",
                "--today",
            ],
        ] {
            let args = ["--output-file", "log.txt"]
                .into_iter()
                .chain(extra)
                .map(str::to_owned);
            assert!(parse(args, Some(1)).is_err());
        }
    }

    #[test]
    fn scopes_timed_command_capture_to_its_listed_generation() -> Result<()> {
        let base = ["--output-file", "log.txt", "--command-id", "37"];
        let parse_args = |extra: &[&str]| {
            parse(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(4),
            )
        };
        assert!(
            parse_args(&[])
                .unwrap_err()
                .to_string()
                .contains("--connection-generation")
        );
        assert!(
            parse_args(&[
                "--connection-generation",
                "5",
                "--from",
                "2026-01-01T00:01:00Z",
                "--before",
                "2026-01-01T00:02:00Z"
            ])
            .is_err()
        );
        let value = serde_json::to_value(parse_args(&["--connection-generation", "5"])?)?;
        assert_eq!(value["pane"], 4);
        assert_eq!(value["connection_generation"], 5);
        assert_eq!(value["command_id"], 37);
        assert!(value["options"].get("range").is_none());
        Ok(())
    }

    #[test]
    fn oom_log_requests_select_a_saved_history_and_optional_bucket() -> Result<()> {
        let base = [
            "--history",
            "health record.json",
            "--output-file",
            "kernel.txt",
        ];
        let parse = |extra: &[&str]| {
            parse_oom(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(7),
            )
        };
        let request = serde_json::to_value(parse(&[])?)?;
        assert_eq!(request["verb"], "ssh-health-oom-log");
        assert_eq!(request["pane"], 7);
        assert!(
            request["history_file"]
                .as_str()
                .unwrap()
                .ends_with("health record.json")
        );
        assert!(
            request["output_file"]
                .as_str()
                .unwrap()
                .ends_with("kernel.txt")
        );
        assert!(request.get("seconds_before_latest_interval").is_none());
        let selected = serde_json::to_value(parse(&[
            "--seconds-before-latest",
            "0",
            "--connection-generation",
            "8",
            "--original-timestamps",
        ])?)?;
        assert_eq!(selected["seconds_before_latest_interval"], 0);
        assert_eq!(selected["connection_generation"], 8);
        assert_eq!(selected["original_timestamps"], true);
        for invalid in [
            &["--history", "second.json"][..],
            &["--seconds-before-latest"],
            &["--seconds-before-latest", "-5"],
            &["--seconds-before-latest", "0.5"],
            &["--connection-generation", "0"],
            &["--pane", "4"],
            &["--boot", "previous"],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
        Ok(())
    }
}
