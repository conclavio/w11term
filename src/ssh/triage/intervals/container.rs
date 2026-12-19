//! Summary attachments for SSH Health's two built-in Docker checks.
use super::{HealthCheckSummary, ReviewedCheck, clean_stdout, counter};
use crate::ssh::health::{ContainerId, ContainerUsage};

pub fn summarize_container_check(
    command: &str,
    check: &ReviewedCheck,
) -> Option<HealthCheckSummary> {
    let (_, target) = command
        .strip_prefix("/bin/sh -c '# Docker container ")?
        .rsplit_once(" w11term-docker-check ")?;
    let id = ContainerId::parse(target.to_owned()).ok()?;
    let stdout = clean_stdout(check)?.strip_suffix('\n')?;
    if stdout.len() > 1024 || !stdout.is_ascii() {
        return None;
    }
    // Rebuild and compare the entire command before interpreting its output.
    let [state, usage] = id.scratchpad_checks();
    let (kind, summary) = if command == state {
        ("State", state_summary(stdout)?)
    } else if command == usage {
        ("Usage", ContainerUsage::scratchpad_summary(stdout)?)
    } else {
        return None;
    };
    Some(HealthCheckSummary {
        label: format!("Docker {}…{} · {kind}", &target[..12], &target[58..]),
        summary,
    })
}

fn state_summary(stdout: &str) -> Option<String> {
    let mut rows = stdout.split('\n');
    let state = rows.next()?.strip_prefix("State: ")?;
    let health = rows.next()?.strip_prefix("Health: ")?;
    let restarts = counter(rows.next()?.strip_prefix("Restarts: ")?)?;
    let oom: bool = rows.next()?.strip_prefix("OOM killed: ")?.parse().ok()?;
    let exit = rows.next()?.strip_prefix("Exit code: ")?;
    let code: i64 = exit.parse().ok()?;
    if rows.next().is_some()
        || code.to_string() != exit
        || !matches!(
            state,
            "created" | "running" | "paused" | "restarting" | "removing" | "exited" | "dead"
        )
        || !matches!(health, "none" | "starting" | "healthy" | "unhealthy")
    {
        return None;
    }
    let killed = if oom { "yes" } else { "no" };
    let mut text =
        format!("Container {state} · Health {health} · Restarts {restarts} · OOM killed {killed}");
    if matches!(state, "exited" | "dead" | "restarting") {
        text.push_str(&format!(" · Exit code {code}"));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::{super::tests::complete, *};

    const STATE: &str =
        "State: running\nHealth: healthy\nRestarts: 3\nOOM killed: false\nExit code: 0\n";
    const USAGE: &str = "CPU: 218.75%\nMemory: 8MiB / 64MiB\nMemory percent: 12.50%\nNetwork I/O: 1.02kB / 0B\nBlock I/O: 4.1MB / 512B\nTasks: 7\n";

    fn commands() -> [String; 2] {
        ContainerId::parse("a".repeat(63) + "1")
            .unwrap()
            .scratchpad_checks()
    }

    #[test]
    fn keeps_container_identity_local_and_reports_only_recorded_exits() {
        let [state, usage] = commands();
        let reading = summarize_container_check(&state, &complete(STATE)).unwrap();
        assert_eq!(reading.label, "Docker aaaaaaaaaaaa…aaaaa1 · State");
        assert_eq!(
            reading.summary,
            "Container running · Health healthy · Restarts 3 · OOM killed no"
        );
        let stopped =
            "State: exited\nHealth: none\nRestarts: 0\nOOM killed: true\nExit code: 137\n";
        let reading = summarize_container_check(&state, &complete(stopped)).unwrap();
        assert_eq!(
            reading.summary,
            "Container exited · Health none · Restarts 0 · OOM killed yes · Exit code 137"
        );
        let reading = summarize_container_check(&usage, &complete(USAGE)).unwrap();
        assert_eq!(reading.label, "Docker aaaaaaaaaaaa…aaaaa1 · Usage");
        assert_eq!(
            reading.summary,
            "Container CPU 218.75% · Memory 8.0 MiB of 64.0 MiB (12.50%) · Tasks 7 · Network totals RX 1020 B / TX 0 B · Block totals read 3.9 MiB / written 512 B"
        );
    }

    #[test]
    fn distinguishes_inactive_counters_from_zero_usage() {
        let [_, usage] = commands();
        let inactive = "CPU: 0.00%\nMemory: 0B / 0B\nMemory percent: 0.00%\nNetwork I/O: 0B / 0B\nBlock I/O: 0B / 0B\nTasks: 0\n";
        let reading = summarize_container_check(&usage, &complete(inactive)).unwrap();
        assert_eq!(reading.summary, "Container resource counters unavailable");
        let idle = inactive.replace("Memory: 0B / 0B", "Memory: 0B / 1GiB");
        let reading = summarize_container_check(&usage, &complete(&idle)).unwrap();
        assert!(reading.summary.contains("Memory 0 B of 1.0 GiB (0.00%)"));
    }

    #[test]
    fn requires_an_exact_command_and_clean_complete_result() {
        let [state, usage] = commands();
        for (cmd, output) in [(&state, STATE), (&usage, USAGE)] {
            for changed in [
                cmd.replace("LC_ALL=C", "LC_ALL=C.UTF-8"),
                cmd[..cmd.len() - 1].to_owned(),
                format!("{cmd} && true"),
                cmd.replace(&"a".repeat(63), &"z".repeat(63)),
            ] {
                assert!(summarize_container_check(&changed, &complete(output)).is_none());
            }
            for check in [
                ReviewedCheck {
                    partial: true,
                    ..complete(output)
                },
                ReviewedCheck {
                    stdout_truncated: true,
                    ..complete(output)
                },
                ReviewedCheck {
                    stderr: "warning".into(),
                    ..complete(output)
                },
                ReviewedCheck {
                    exit_status: Some(82),
                    ..complete(output)
                },
                complete(output.trim_end()),
                complete(&format!("{output}Tasks: 2\n")),
            ] {
                assert!(summarize_container_check(cmd, &check).is_none());
            }
        }
        assert!(summarize_container_check(&usage, &complete(STATE)).is_none());
        assert!(summarize_container_check(&state, &complete(USAGE)).is_none());
    }

    #[test]
    fn rejects_unrecognized_container_fields_and_incomplete_counters() {
        let [state, usage] = commands();
        for value in [
            STATE.replace("running", "my-host"),
            STATE.replace("healthy", "private"),
            STATE.replace("false", "unknown"),
            STATE.replace("Restarts: 3", "Restarts: -1"),
            STATE.replace("Exit code: 0", "Exit code: 0 extra"),
            STATE.replace("Health: healthy", "State: paused"),
        ] {
            assert!(summarize_container_check(&state, &complete(&value)).is_none());
        }
        for value in [
            USAGE.replace("218.75%", "N/A"),
            USAGE.replace("8MiB", "NaNMiB"),
            USAGE.replace("64MiB", "0B"),
            USAGE.replace("1.02kB", "-1B"),
            USAGE.replace("4.1MB", "9000EB"),
            USAGE.replace(" / 512B", ""),
            USAGE.replace("Tasks: 7", "Tasks: 7 private"),
        ] {
            assert!(summarize_container_check(&usage, &complete(&value)).is_none());
        }
    }
}
