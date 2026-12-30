//! Evidence for a single inspection. Never serialize the full systemctl result.
use super::{MainExit, ServiceDetails};
use chrono::{Local, SecondsFormat};

impl ServiceDetails {
    pub fn analysis_excerpt(&self) -> Option<String> {
        let mut lines = Vec::new();
        // Even state properties are remote strings. Keep unfamiliar values
        // out of the draft rather than treating them as trusted enum names.
        for (key, value, allowed) in [
            (
                "LoadState",
                &self.load,
                "loaded stub bad-setting error merged masked",
            ),
            (
                "ActiveState",
                &self.active,
                "active reloading inactive failed activating deactivating maintenance refreshing",
            ),
            (
                "SubState",
                &self.sub,
                "dead dead-before-auto-restart failed failed-before-auto-restart condition start-pre start start-post running exited reload reload-signal reload-notify stop stop-watchdog stop-sigterm stop-sigkill stop-post final-watchdog final-sigterm final-sigkill auto-restart auto-restart-queued clean cleaning",
            ),
            (
                "Result",
                &self.result,
                "success resources protocol timeout exit-code signal core-dump watchdog start-limit-hit oom-kill exec-condition skip-condition",
            ),
            (
                "Type",
                &self.service_type,
                "simple exec forking oneshot dbus notify notify-reload idle",
            ),
            (
                "Restart",
                &self.restart_policy,
                "no on-success on-failure on-abnormal on-watchdog on-abort always",
            ),
            (
                "UnitFileState",
                &self.unit_state,
                "enabled enabled-runtime linked linked-runtime alias masked masked-runtime static disabled indirect generated transient bad",
            ),
        ] {
            if let Some(value) = value
                .as_deref()
                .filter(|v| allowed.split_ascii_whitespace().any(|token| token == *v))
            {
                lines.push(format!("{key}={value}"));
            }
        }
        for (key, value) in [
            ("NeedDaemonReload", self.needs_daemon_reload),
            ("DynamicUser", self.dynamic_user),
        ] {
            if let Some(value) = value {
                lines.push(format!("{key}={value}"));
            }
        }
        if let Some(exit) = &self.main_exit {
            let (reason, status) = match exit {
                MainExit::Exited(code) => ("exited", code),
                MainExit::Killed(signal) => ("killed", signal),
                MainExit::Dumped(signal) => ("dumped", signal),
            };
            lines.push(format!("ExecMainCode={reason}\nExecMainStatus={status}"));
        }
        for (key, stamp) in [
            ("ExecMainStartTimestamp", self.started),
            ("ExecMainExitTimestamp", self.finished),
        ] {
            if let Some(stamp) = stamp {
                let local = stamp
                    .with_timezone(&Local)
                    .to_rfc3339_opts(SecondsFormat::Secs, false);
                lines.push(format!("{key}={local}"));
            }
        }
        for (key, value) in [
            ("StatusErrno", self.status_errno.map(|v| u64::from(v.get()))),
            ("NRestarts", self.restarts),
            ("MemoryCurrent", self.memory),
            ("MemoryPeak", self.memory_peak),
            ("MemoryHigh", self.memory_high),
            ("EffectiveMemoryHigh", self.effective_memory_high),
            ("MemoryMax", self.memory_max),
            ("EffectiveMemoryMax", self.effective_memory_max),
            ("MemorySwapCurrent", self.swap),
            ("MemorySwapPeak", self.swap_peak),
            ("MemorySwapMax", self.swap_max),
            ("CPUUsageNSec", self.cpu_nanos),
            ("TasksCurrent", self.tasks),
            ("TasksMax", self.tasks_max),
            ("EffectiveTasksMax", self.effective_tasks_max),
        ] {
            if let Some(value) = value {
                lines.push(format!("{key}={value}"));
            }
        }
        (!lines.is_empty()).then(|| format!(
            "Linux systemd service · Single snapshot\nUnit identity and free text omitted. Missing properties are unknown. Memory and swap in bytes, CPU time cumulative in nanoseconds.\n\n{}",
            lines.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ServiceUnit, parse};

    fn excerpt(properties: &str) -> Option<String> {
        let unit = ServiceUnit::parse("private.service").unwrap();
        parse(
            &unit,
            format!("Id=private.service\n{properties}").as_bytes(),
        )
        .unwrap()
        .analysis_excerpt()
    }

    #[test]
    fn service_review_omits_identity_free_text_unrecognized_states_and_unset_counters() {
        let private = concat!(
            "Description=private\nMainPID=42424\nInvocationID=0123456789abcdef0123456789abcdef\n",
            "User=private\nGroup=private\nStatusText=private\nSubState=private\nResult=private\n",
            "FragmentPath=/private\nControlGroup=/private\nWorkingDirectory=/private\n",
            "DropInPaths=/private/secret.conf\nMemoryMax=18446744073709551615\n",
        );
        assert!(excerpt(private).is_none());
        let text = excerpt(&format!("{private}ActiveState=failed\nExecMainCode=2\nExecMainStatus=9\nNRestarts=0\nTasksCurrent=0")).unwrap();
        assert_eq!(
            text.split_once("\n\n").unwrap().1,
            "ActiveState=failed\nExecMainCode=killed\nExecMainStatus=9\nNRestarts=0\nTasksCurrent=0"
        );
        assert!(!text.contains("private"));
    }

    #[test]
    fn service_review_keeps_the_failure_and_effective_limits_with_their_units() {
        let text = excerpt(concat!(
            "LoadState=loaded\nActiveState=failed\nSubState=failed\nResult=exit-code\n",
            "ExecMainCode=1\nExecMainStatus=17\nStatusErrno=13\nNRestarts=3\n",
            "Restart=on-failure\nUnitFileState=enabled\nNeedDaemonReload=yes\n",
            "MemoryCurrent=1024\nEffectiveMemoryMax=4096\nCPUUsageNSec=1000000\n",
            "ExecMainExitTimestamp=Sat 2026-12-26 00:00:00 UTC\n"
        ))
        .unwrap();
        for field in [
            "Result=exit-code",
            "ExecMainCode=exited",
            "ExecMainStatus=17",
            "StatusErrno=13",
            "NRestarts=3",
            "NeedDaemonReload=true",
            "Restart=on-failure",
            "UnitFileState=enabled",
            "MemoryCurrent=1024",
            "EffectiveMemoryMax=4096",
            "CPUUsageNSec=1000000",
        ] {
            assert!(text.lines().any(|line| line == field), "{field}");
        }
        let exit = text
            .lines()
            .find_map(|line| line.strip_prefix("ExecMainExitTimestamp="))
            .unwrap();
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(exit)
                .unwrap()
                .timestamp(),
            1798243200
        );
    }
}
