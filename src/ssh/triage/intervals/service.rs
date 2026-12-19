//! Service observations for the editable checks offered by SSH Health.
use super::{HealthCheckSummary, ReviewedCheck, clean_stdout, counter};
use crate::ssh::health::{ServiceUnit, log_snapshot::text::exact_timestamp};
use std::collections::BTreeMap;

pub fn summarize_service_check(command: &str, check: &ReviewedCheck) -> Option<HealthCheckSummary> {
    if !command.starts_with("systemctl ") && !command.starts_with("journalctl ") {
        return None;
    }
    let name = command.strip_suffix('\'')?.rsplit_once('\'')?.1;
    let unit = ServiceUnit::parse_instance(name).ok()?;
    let [state, journal] = unit.scratchpad_checks()?;
    let stdout = clean_stdout(check)?.strip_suffix('\n')?;
    let (kind, summary) = if command == state {
        ("Service state", state_summary(name, stdout)?)
    } else if command == journal {
        ("Journal", journal_summary(name, stdout)?)
    } else {
        return None;
    };
    Some(HealthCheckSummary {
        label: format!("{name} · {kind}"),
        summary,
    })
}

fn state_summary(name: &str, stdout: &str) -> Option<String> {
    // Emit only known systemd values and numbers. A property can contain
    // arbitrary remote text, even on an otherwise successful check.
    let mut props = BTreeMap::new();
    for row in stdout.lines() {
        let (key, value) = row.split_once('=')?;
        if !matches!(
            key,
            "Id" | "ActiveState"
                | "SubState"
                | "Result"
                | "MainPID"
                | "NRestarts"
                | "ExecMainCode"
                | "ExecMainStatus"
                | "ActiveEnterTimestamp"
                | "InactiveEnterTimestamp"
        ) || props.insert(key, value).is_some()
        {
            return None;
        }
    }
    if *props.get("Id")? != name {
        return None;
    }
    let active = *props.get("ActiveState")?;
    let sub = *props.get("SubState")?;
    let result = *props.get("Result")?;
    if !matches!(
        active,
        "active"
            | "inactive"
            | "reloading"
            | "failed"
            | "activating"
            | "deactivating"
            | "maintenance"
            | "refreshing"
    ) || !matches!(
        sub,
        "running"
            | "exited"
            | "failed"
            | "dead"
            | "dead-before-auto-restart"
            | "failed-before-auto-restart"
            | "condition"
            | "start-pre"
            | "start"
            | "start-post"
            | "reload"
            | "reload-signal"
            | "reload-notify"
            | "stop"
            | "stop-watchdog"
            | "stop-sigterm"
            | "stop-sigkill"
            | "stop-post"
            | "final-watchdog"
            | "final-sigterm"
            | "final-sigkill"
            | "auto-restart"
            | "auto-restart-queued"
            | "cleaning"
    ) || !matches!(
        result,
        "success"
            | "resources"
            | "protocol"
            | "timeout"
            | "exit-code"
            | "signal"
            | "core-dump"
            | "watchdog"
            | "start-limit-hit"
            | "oom-kill"
            | "exec-condition"
            | "skip-condition"
    ) {
        return None;
    }
    let number = |key: &str| u32::try_from(counter(props.get(key)?)?).ok();
    let restarts = number("NRestarts")?;
    let pid = number("MainPID")?;
    let mut text =
        format!("Service {active} ({sub}) · Result {result} · Automatic restarts {restarts}");
    if pid == 0 {
        text.push_str(" · No main process");
    }
    // systemd uses the waitid code to distinguish an exit from a signal.
    match (number("ExecMainCode")?, number("ExecMainStatus")?) {
        (0, 0) => (),
        (1, status @ 0..=255) => text.push_str(&format!(" · Main exit status {status}")),
        (2, signal @ 1..=64) => text.push_str(&format!(" · Main killed by signal {signal}")),
        (3, signal @ 1..=64) => text.push_str(&format!(" · Main dumped core on signal {signal}")),
        _ => return None,
    }
    Some(text)
}

fn journal_summary(name: &str, stdout: &str) -> Option<String> {
    if stdout == "-- No entries --" {
        return Some("Service journal · No entries returned".into());
    }
    let mut stamps = Vec::new();
    let mut failures = 0;
    let mut restarts = 0;
    let mut start = 0;
    let mut peak = 0;
    let mut entry_open = false;
    for line in stdout.lines() {
        if entry_open && line.starts_with(' ') {
            continue;
        }
        if let Some(id) = line
            .strip_prefix("-- Boot ")
            .and_then(|s| s.strip_suffix(" --"))
            && id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            entry_open = false;
            continue;
        }
        let (stamp, message) = line.split_once(' ')?;
        let time = exact_timestamp(stamp)?;
        let (host, message) = message.split_once(' ')?;
        if host.is_empty()
            || message.trim().is_empty()
            || stamps.len() == 60
            || stamps.last().is_some_and(|prev| *prev > time)
        {
            return None;
        }
        stamps.push(time);
        entry_open = true;
        // The densest half-open one-second window, across time zone changes.
        while time.signed_duration_since(stamps[start]).num_seconds() >= 1 {
            start += 1;
        }
        peak = peak.max(stamps.len() - start);

        // Match only manager messages naming this exact unit. Application
        // mentions of "failed" are not evidence of a systemd failure.
        if let Some(report) = message
            .strip_prefix("systemd[1]: ")
            .and_then(|s| s.strip_prefix(name))
            .and_then(|s| s.strip_prefix(": "))
        {
            if report.starts_with("Failed with result ") {
                failures += 1;
            } else if report.starts_with("Scheduled restart job,") {
                restarts += 1;
            }
        }
    }
    if !entry_open {
        return None;
    }
    let span = stamps.last()?.signed_duration_since(*stamps.first()?);
    let mut text = format!(
        "Service journal · Entries {} · Span {:.3} s · Peak entries in 1 s {peak}",
        stamps.len(),
        span.num_milliseconds() as f64 / 1000.0
    );
    if failures > 0 {
        text.push_str(&format!(" · Failure messages {failures}"));
    }
    if restarts > 0 {
        text.push_str(&format!(" · Restart scheduling messages {restarts}"));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::super::tests::complete;
    use super::*;

    const STATE: &str = concat!(
        "Result=exit-code\nMainPID=0\nNRestarts=3\nExecMainCode=1\nExecMainStatus=17\n",
        "Id=worker@private.service\nActiveState=failed\nSubState=failed\n",
        "ActiveEnterTimestamp=Tue 2026-01-13 12:34:56 UTC\nInactiveEnterTimestamp=\n"
    );
    const LOG: &str = concat!(
        "2026-11-01T01:59:59.500000-0700 private systemd[1]: worker@private.service: Failed with result 'exit-code'.\n",
        "    private continuation\n",
        "2026-11-01T01:00:00.000000-0800 private systemd[1]: worker@private.service: Scheduled restart job, restart counter is at 123.\n",
        "2026-11-01T01:00:00.100000-0800 private worker[456]: worker@private.service: Failed with result 'exit-code'.\n",
        "-- Boot 0123456789abcdef0123456789abcdef --\n",
        "2026-11-01T01:00:01.000000-0800 private systemd[1]: other.service: Failed with result 'timeout'.\n",
    );

    fn commands() -> [String; 2] {
        ServiceUnit::parse_instance("worker@private.service")
            .unwrap()
            .scratchpad_checks()
            .unwrap()
    }

    #[test]
    fn service_state_omits_names_times_and_pid_and_distinguishes_signals() {
        let [state, _] = commands();
        let result = summarize_service_check(&state, &complete(STATE)).unwrap();
        assert_eq!(result.label, "worker@private.service · Service state");
        assert_eq!(
            result.summary,
            "Service failed (failed) · Result exit-code · Automatic restarts 3 · No main process · Main exit status 17"
        );
        let running = STATE
            .replace("=failed", "=active")
            .replace("SubState=active", "SubState=running")
            .replace("exit-code", "success")
            .replace("Code=1", "Code=0")
            .replace("Status=17", "Status=0")
            .replace("PID=0", "PID=31257");
        let summary = summarize_service_check(&state, &complete(&running)).unwrap();
        assert_eq!(
            summary.summary,
            "Service active (running) · Result success · Automatic restarts 3"
        );
        for (code, expected) in [
            (2, "Main killed by signal 9"),
            (3, "Main dumped core on signal 9"),
        ] {
            let output = STATE
                .replace("Code=1", &format!("Code={code}"))
                .replace("Status=17", "Status=9");
            assert!(
                summarize_service_check(&state, &complete(&output))
                    .unwrap()
                    .summary
                    .ends_with(expected)
            );
        }
    }

    #[test]
    fn journal_counts_entries_across_offset_changes_without_copying_messages() {
        let [_, journal] = commands();
        let result = summarize_service_check(&journal, &complete(LOG)).unwrap();
        assert_eq!(result.label, "worker@private.service · Journal");
        assert_eq!(
            result.summary,
            "Service journal · Entries 4 · Span 1.500 s · Peak entries in 1 s 3 · Failure messages 1 · Restart scheduling messages 1"
        );
        assert_eq!(
            summarize_service_check(&journal, &complete("-- No entries --\n"))
                .unwrap()
                .summary,
            "Service journal · No entries returned"
        );
    }

    #[test]
    fn skip_changed_commands_and_incomplete_or_malformed_evidence() {
        let [state, journal] = commands();
        for (cmd, stdout) in [(&state, STATE), (&journal, LOG)] {
            assert!(
                summarize_service_check(&format!("echo ignored && {cmd}"), &complete(stdout))
                    .is_none()
            );
            assert!(
                summarize_service_check(&cmd.replace("--no-pager", "--quiet"), &complete(stdout))
                    .is_none()
            );
            assert!(summarize_service_check(cmd, &complete(stdout.trim_end())).is_none());
            for result in [
                ReviewedCheck {
                    stdout_truncated: true,
                    ..complete(stdout)
                },
                ReviewedCheck {
                    partial: true,
                    ..complete(stdout)
                },
                ReviewedCheck {
                    stderr: "warning".into(),
                    ..complete(stdout)
                },
                ReviewedCheck {
                    exit_status: Some(1),
                    ..complete(stdout)
                },
            ] {
                assert!(summarize_service_check(cmd, &result).is_none());
            }
        }
        for malformed in [
            STATE.replace("worker@private", "other"),
            STATE.replace("ActiveState=failed", "ActiveState=private"),
            STATE.replace("SubState=failed", "SubState=private"),
            STATE.replace("exit-code", "private"),
            STATE.replace("NRestarts=3\n", ""),
            STATE.replace("MainPID=0", "MainPID=-1"),
            STATE.replace("Status=17", "Status=256"),
            format!("{STATE}NRestarts=7\n"),
        ] {
            assert!(summarize_service_check(&state, &complete(&malformed)).is_none());
        }
        for malformed in [
            LOG.replace("01:00:01", "00:00:01"),
            LOG.replace("2026-11-01", "invalid"),
            LOG.replace("    private", "private"),
            format!("{LOG}-- Boot 0123456789abcdef0123456789abcdef --\n"),
            "2026-01-01T00:00:00.000000+0000 private x\n".repeat(61),
        ] {
            assert!(summarize_service_check(&journal, &complete(&malformed)).is_none());
        }
    }
}
