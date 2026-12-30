mod review;

use super::{
    InvocationId, QUERY_DEADLINE, ServiceEnablement, ServiceUnit, Target, UnitFileAction, triage,
};
use crate::ssh::health::ServiceMainProcess;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDateTime, Utc};
use std::{
    collections::{BTreeMap, HashSet},
    num::NonZeroU32,
};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../../health-service-details.sh");
const MAX_OUTPUT: usize = 32 * 1024;

#[derive(Debug)]
pub struct ServiceDetails {
    pub unit: ServiceUnit,
    pub description: Option<String>,
    pub load: Option<String>,
    pub active: Option<String>,
    pub sub: Option<String>,
    pub result: Option<String>,
    pub status_text: Option<String>,
    pub status_errno: Option<NonZeroU32>,
    pub needs_daemon_reload: Option<bool>,
    pub main_pid: Option<NonZeroU32>,
    pub invocation_id: Option<InvocationId>,
    pub main_exit: Option<MainExit>,
    pub restarts: Option<u64>,
    pub started: Option<DateTime<Utc>>,
    pub finished: Option<DateTime<Utc>>,
    pub service_type: Option<String>,
    pub user: Option<String>,
    pub group: Option<String>,
    pub dynamic_user: Option<bool>,
    pub restart_policy: Option<String>,
    pub unit_state: Option<String>,
    pub unit_file: Option<String>,
    pub working_directory: Option<String>,
    system_root: bool,
    pub drop_in_paths: Option<Vec<String>>,
    pub control_group: Option<String>,
    pub memory: Option<u64>,
    pub memory_peak: Option<u64>,
    pub memory_high: Option<u64>,
    pub effective_memory_high: Option<u64>,
    pub memory_max: Option<u64>,
    pub effective_memory_max: Option<u64>,
    pub swap: Option<u64>,
    pub swap_peak: Option<u64>,
    pub swap_max: Option<u64>,
    pub cpu_nanos: Option<u64>,
    pub tasks: Option<u64>,
    pub tasks_max: Option<u64>,
    pub effective_tasks_max: Option<u64>,
}

impl ServiceDetails {
    /// This is the unit setting, independent of the live PID and its cwd.
    /// Never expand ~ as the SSH account or interpret a guest root as the host.
    pub fn configured_directory(&self) -> Option<&str> {
        if !self.system_root || self.load.as_deref() != Some("loaded") {
            return None;
        }
        let raw = self.working_directory.as_deref()?;
        let path = raw.strip_prefix('-').unwrap_or(raw);
        (path.len() <= 4096
            && !path.contains('\\')
            && crate::diagnostic_text::approval_text(path) == path
            && crate::profiles::bookmark_directory(path) == Some(path))
        .then_some(path)
    }

    pub fn enablement(&self, requested: &ServiceUnit) -> Option<ServiceEnablement> {
        let action = UnitFileAction::for_state(self.load.as_deref(), self.unit_state.as_deref())?;
        let file = self.unit_file.as_deref()?;
        if !requested.has_journal()
            || !self.unit.has_journal()
            || !file.starts_with('/')
            || file == "/dev/null"
        {
            return None;
        }
        Some(ServiceEnablement {
            requested: requested.clone(),
            unit: self.unit.clone(),
            file: file.to_owned(),
            action,
        })
    }

    pub fn main_process(&self) -> Option<ServiceMainProcess> {
        Some(ServiceMainProcess::new(
            &self.unit,
            self.main_pid?,
            self.invocation_id.clone()?,
        ))
    }

    pub fn configuration_location<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        super::configuration_file_location(
            path,
            self.load.as_deref(),
            self.unit_file.as_deref(),
            self.drop_in_paths.as_deref(),
        )
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum MainExit {
    Exited(u32),
    Killed(u32),
    Dumped(u32),
}

impl Target {
    pub fn service_details_blocking(
        self,
        unit: ServiceUnit,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ServiceDetails> {
        let output = self.read_blocking(
            "SSH systemd service details",
            command(&unit)?,
            QUERY_DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&unit, &output)
    }
}

fn command(unit: &ServiceUnit) -> Result<String> {
    ensure!(unit.has_journal(), "Select a specific service instance");
    Ok(format!(
        "/bin/sh -c {} w11term-health-service-details {}",
        triage::quote(PROBE),
        triage::quote(unit.name()),
    ))
}

fn parse(requested: &ServiceUnit, output: &[u8]) -> Result<ServiceDetails> {
    let text = std::str::from_utf8(output).context("Systemd service details are not UTF-8")?;
    let mut properties = BTreeMap::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once('=')
            .context("Invalid systemd service property")?;
        ensure!(
            properties.insert(key, value).is_none(),
            "Duplicate systemd service property"
        );
    }
    let property = |name| {
        properties
            .get(name)
            .copied()
            .filter(|value| !value.is_empty())
    };
    let name = property("Id").context("Systemd did not return a service ID")?;
    let unit = ServiceUnit::parse(name)?;
    ensure!(
        unit == *requested
            || property("Names")
                .and_then(shlex::split)
                .is_some_and(|names| { names.iter().any(|name| name == requested.name()) }),
        "Systemd no longer reports the selected service"
    );
    ensure!(
        property("LoadState") != Some("not-found"),
        "Systemd no longer reports the selected service"
    );
    let string = |name| property(name).map(str::to_owned);
    let boolean = |name| match property(name) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };
    let number = |name| {
        property(name)
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|&value| value != u64::MAX)
    };
    let time = |name| {
        NaiveDateTime::parse_from_str(property(name)?, "%a %Y-%m-%d %H:%M:%S UTC")
            .ok()
            .map(|time| time.and_utc())
    };
    let main_exit = || {
        let code = number("ExecMainCode")?;
        let status = u32::try_from(number("ExecMainStatus")?).ok()?;
        match code {
            1 => Some(MainExit::Exited(status)),
            2 => Some(MainExit::Killed(status)),
            3 => Some(MainExit::Dumped(status)),
            _ => None,
        }
    };
    Ok(ServiceDetails {
        unit,
        description: string("Description"),
        load: string("LoadState"),
        active: string("ActiveState"),
        sub: string("SubState"),
        result: string("Result"),
        status_text: string("StatusText").filter(|s| !s.trim().is_empty()),
        status_errno: property("StatusErrno")
            .and_then(|value| value.parse::<NonZeroU32>().ok())
            .filter(|v| v.get() <= i32::MAX as u32),
        needs_daemon_reload: boolean("NeedDaemonReload"),
        main_pid: property("MainPID").and_then(|value| value.parse().ok()),
        invocation_id: property("InvocationID").and_then(InvocationId::parse),
        main_exit: main_exit(),
        restarts: number("NRestarts"),
        started: time("ExecMainStartTimestamp"),
        finished: time("ExecMainExitTimestamp"),
        service_type: string("Type"),
        user: string("User"),
        group: string("Group"),
        dynamic_user: boolean("DynamicUser"),
        restart_policy: string("Restart"),
        unit_state: string("UnitFileState"),
        unit_file: string("FragmentPath"),
        working_directory: string("WorkingDirectory"),
        // Require the two standard root properties to be present. Older
        // managers can omit properties they do not implement.
        system_root: matches!(properties.get("RootDirectory").copied(), Some("" | "/"))
            && properties.get("RootImage").copied() == Some("")
            && property("RootDirectoryFileDescriptor").is_none()
            && property("RootMStack").is_none(),
        drop_in_paths: parse_drop_ins(property("DropInPaths").unwrap_or_default()),
        control_group: string("ControlGroup"),
        memory: number("MemoryCurrent"),
        memory_peak: number("MemoryPeak"),
        memory_high: number("MemoryHigh"),
        effective_memory_high: number("EffectiveMemoryHigh"),
        memory_max: number("MemoryMax"),
        effective_memory_max: number("EffectiveMemoryMax"),
        swap: number("MemorySwapCurrent"),
        swap_peak: number("MemorySwapPeak"),
        swap_max: number("MemorySwapMax"),
        cpu_nanos: number("CPUUsageNSec"),
        tasks: number("TasksCurrent"),
        tasks_max: number("TasksMax"),
        effective_tasks_max: number("EffectiveTasksMax"),
    })
}

pub(super) fn parse_drop_ins(value: &str) -> Option<Vec<String>> {
    // systemctl shell-quotes string arrays. Decode the reported words as text.
    let paths = shlex::split(value)?;
    let mut seen = HashSet::new();
    paths
        .iter()
        .all(|path| path.starts_with('/') && path.ends_with(".conf") && seen.insert(path))
        .then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_one_literal_instance_with_an_explicit_property_list() -> Result<()> {
        let unit = ServiceUnit::parse(r"worker@host\x2dgroup.service")?;
        let command = command(&unit)?;
        assert!(
            command.ends_with(r" w11term-health-service-details 'worker@host\x2dgroup.service'")
        );
        assert!(PROBE.contains("TZ=UTC0"));
        assert!(PROBE.contains("User,Group,DynamicUser,"));
        assert!(PROBE.contains("WorkingDirectory,RootDirectory,RootImage"));
        assert!(PROBE.contains(r#"show -- "$1""#));
        assert!(!PROBE.contains("Environment"));
        assert!(!PROBE.contains("ExecStart"));
        assert!(super::command(&ServiceUnit::parse("worker@.service")?).is_err());
        Ok(())
    }

    #[test]
    fn resource_limits_distinguish_unit_and_effective_values() -> Result<()> {
        let unit = ServiceUnit::parse_instance("worker.service")?;
        let details = parse(
            &unit,
            b"Id=worker.service\nMemoryCurrent=100\nMemoryPeak=128\n\
            MemoryHigh=160\nEffectiveMemoryHigh=120\nMemoryMax=infinity\nEffectiveMemoryMax=256\n\
            MemorySwapCurrent=0\nMemorySwapMax=0\nMemorySwapPeak=[not set]\n\
            TasksCurrent=2\nTasksMax=40\nEffectiveTasksMax=10\n",
        )?;
        assert_eq!(details.memory, Some(100));
        assert_eq!(details.memory_peak, Some(128));
        assert_eq!(details.memory_high, Some(160));
        assert_eq!(details.effective_memory_high, Some(120));
        assert_eq!(details.memory_max, None);
        assert_eq!(details.effective_memory_max, Some(256));
        assert_eq!(details.swap, Some(0));
        assert_eq!(details.swap_max, Some(0));
        assert_eq!(details.swap_peak, None);
        assert_eq!(details.tasks_max, Some(40));
        assert_eq!(details.effective_tasks_max, Some(10));
        let old = parse(&unit, b"Id=worker.service\nMemoryMax=18446744073709551615\nMemoryPeak=-1\nTasksMax=infinity\n")?;
        assert_eq!(old.memory_max, None);
        assert_eq!(old.memory_peak, None);
        assert_eq!(old.effective_memory_max, None);
        assert_eq!(old.tasks_max, None);
        assert_eq!(old.effective_tasks_max, None);
        for key in [
            "MemoryPeak",
            "EffectiveMemoryHigh",
            "EffectiveMemoryMax",
            "MemorySwapPeak",
            "EffectiveTasksMax",
        ] {
            assert!(PROBE.contains(key), "{key}");
        }
        Ok(())
    }

    #[test]
    fn service_report_is_distinct_from_main_exit_and_manager_reload_state() -> Result<()> {
        let unit = ServiceUnit::parse_instance("worker.service")?;
        let details = parse(&unit, b"Id=worker.service\nStatusText=Loading = 75%\nStatusErrno=5\nNeedDaemonReload=yes\nExecMainCode=1\nExecMainStatus=17\n")?;
        assert_eq!(details.status_text.as_deref(), Some("Loading = 75%"));
        assert_eq!(details.status_errno, NonZeroU32::new(5));
        assert_eq!(details.needs_daemon_reload, Some(true));
        assert!(matches!(details.main_exit, Some(MainExit::Exited(17))));
        for field in ["StatusText", "StatusErrno", "NeedDaemonReload"] {
            assert!(PROBE.contains(field));
        }
        for (properties, expected) in [
            ("", None),
            (
                "StatusText=\nStatusErrno=0\nNeedDaemonReload=no",
                Some(false),
            ),
            (
                "StatusText=  \nStatusErrno=-5\nNeedDaemonReload=unknown",
                None,
            ),
            ("StatusErrno=2147483648", None),
        ] {
            let details = parse(
                &unit,
                format!("Id=worker.service\n{properties}\n").as_bytes(),
            )?;
            assert!(details.status_text.is_none());
            assert!(details.status_errno.is_none());
            assert_eq!(details.needs_daemon_reload, expected);
        }
        Ok(())
    }

    #[test]
    fn service_account_does_not_assume_a_user_or_group_when_omitted() -> Result<()> {
        let unit = ServiceUnit::parse_instance("worker.service")?;
        let read = |properties: &str| {
            parse(
                &unit,
                format!("Id=worker.service\nMainPID=0\n{properties}").as_bytes(),
            )
        };
        let details = read("User=worker\nGroup=1002\nDynamicUser=no\n")?;
        assert_eq!(details.user.as_deref(), Some("worker"));
        assert_eq!(details.group.as_deref(), Some("1002"));
        assert_eq!(details.dynamic_user, Some(false));
        let dynamic = read("User=\nGroup=\nDynamicUser=yes\n")?;
        assert_eq!(dynamic.user, None);
        assert_eq!(dynamic.group, None);
        assert_eq!(dynamic.dynamic_user, Some(true));
        for properties in ["", "DynamicUser=maybe\n"] {
            let omitted = read(properties)?;
            assert_eq!(omitted.user, None);
            assert_eq!(omitted.group, None);
            assert_eq!(omitted.dynamic_user, None);
        }
        Ok(())
    }

    #[test]
    fn configured_directory_is_independent_of_pid_and_must_be_a_literal_host_path() -> Result<()> {
        let unit = ServiceUnit::parse_instance("worker.service")?;
        let probe = |value: &str, root: &str| {
            parse(&unit, format!("Id=worker.service\nLoadState=loaded\nActiveState=inactive\nMainPID=0\nWorkingDirectory={value}\n{root}").as_bytes())
        };
        let host = "RootDirectory=\nRootImage=\n";
        for (setting, expected) in [
            ("/srv/demo app", "/srv/demo app"),
            ("-/opt/work", "/opt/work"),
            ("/", "/"),
        ] {
            let details = probe(setting, host)?;
            assert!(details.main_pid.is_none());
            assert_eq!(details.configured_directory(), Some(expected));
        }
        for value in [
            "~",
            "-~",
            "",
            "srv/app",
            "/a/../b",
            "/dir//file",
            "/dir\tname",
            r"/dir\x20name",
        ] {
            assert!(
                probe(value, host)?.configured_directory().is_none(),
                "{value}"
            );
        }
        for root in [
            "",
            "RootDirectory=/image\nRootImage=\n",
            "RootDirectory=\nRootImage=/image.raw\n",
            "RootDirectory=\nRootImage=\nRootDirectoryFileDescriptor=3\n",
            "RootDirectory=\nRootImage=\nRootMStack=test\n",
        ] {
            let details = probe("/srv/app", root)?;
            assert_eq!(details.working_directory.as_deref(), Some("/srv/app"));
            assert!(details.configured_directory().is_none());
        }
        let mut masked = probe("/srv/app", host)?;
        masked.load = Some("masked".into());
        assert!(masked.configured_directory().is_none());
        Ok(())
    }

    #[test]
    fn enablement_requires_a_supported_file_state_and_a_concrete_canonical_unit() -> Result<()> {
        let requested = ServiceUnit::parse_instance("worker@demo.service")?;
        let output = b"Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\n\
            LoadState=loaded\nUnitFileState=disabled\nFragmentPath=/etc/systemd/system/worker@.service\n";
        let mut details = parse(&requested, output)?;
        let change = details.enablement(&requested).unwrap();
        assert_eq!(change.requested(), &requested);
        assert_eq!(change.unit().name(), "worker@canonical.service");
        assert_eq!(change.action(), UnitFileAction::Enable);
        details.unit_state = Some("enabled".into());
        assert_eq!(
            details.enablement(&requested).unwrap().action(),
            UnitFileAction::Disable
        );
        for invalid in ["static", "enabled-runtime", "alias", "masked"] {
            details.unit_state = Some(invalid.into());
            assert!(details.enablement(&requested).is_none(), "{invalid}");
        }
        details.unit_state = Some("enabled".into());
        details.unit_file = None;
        assert!(details.enablement(&requested).is_none());
        Ok(())
    }

    #[test]
    fn recognizes_an_exact_alias_and_preserves_missing_counters_and_exit_kind() -> Result<()> {
        let unit = ServiceUnit::parse("dbus-alias.service")?;
        let output = b"Id=dbus.service\nNames=dbus.service dbus-alias.service\nLoadState=loaded\n\
            MainPID=0\nExecMainCode=2\nExecMainStatus=9\nNRestarts=0\n\
            ExecMainStartTimestamp=Tue 2026-06-30 00:05:00 UTC\nExecMainExitTimestamp=\n\
            MemoryCurrent=[not set]\nCPUUsageNSec=18446744073709551615\nTasksCurrent=0\n\
            FragmentPath=/etc/systemd/system/dbus=foo.service\n";
        let details = parse(&unit, output)?;
        assert_eq!(details.unit.name(), "dbus.service");
        assert_eq!(details.main_pid, None);
        assert_eq!(details.main_exit, Some(MainExit::Killed(9)));
        assert_eq!(details.restarts, Some(0));
        assert_eq!(
            details.started.unwrap().to_rfc3339(),
            "2026-06-30T00:05:00+00:00"
        );
        assert_eq!(details.finished, None);
        assert_eq!(details.memory, None);
        assert_eq!(details.cpu_nanos, None);
        assert_eq!(details.tasks, Some(0));
        assert_eq!(
            details.unit_file.as_deref(),
            Some("/etc/systemd/system/dbus=foo.service")
        );
        assert!(parse(&ServiceUnit::parse("unrelated.service")?, output).is_err());
        assert!(parse(&unit, b"Id=dbus-alias.service\nLoadState=not-found\n").is_err());
        assert!(parse(&unit, b"Id=dbus-alias.service\nId=other.service\n").is_err());
        Ok(())
    }

    #[test]
    fn offers_only_literal_absolute_file_locations_for_unmasked_units() -> Result<()> {
        let unit = ServiceUnit::parse("worker.service")?;
        let mut details = parse(
            &unit,
            "Id=worker.service\nLoadState=loaded\nFragmentPath=/run/service units/worker's café.service\n"
                .as_bytes(),
        )?;
        assert_eq!(
            details.configuration_location("/run/service units/worker's café.service"),
            Some(("/run/service units", "worker's café.service"))
        );
        details.unit_file = Some("/worker.service".into());
        assert_eq!(
            details.configuration_location("/worker.service"),
            Some(("/", "worker.service"))
        );
        for path in [
            "/",
            "/dev/null",
            "/run/worker.service/",
            "/run//worker.service",
            "/run/../worker.service",
            "/run/./worker.service",
            "/run/worker\\other.service",
            "/run/worker\nother.service",
            "worker.service",
            "[unprintable]",
        ] {
            details.unit_file = Some(path.into());
            assert!(details.configuration_location(path).is_none(), "{path:?}");
        }
        details.unit_file = Some("/worker.service".into());
        details.load = Some("masked".into());
        assert!(details.configuration_location("/worker.service").is_none());
        Ok(())
    }

    #[test]
    fn decodes_literal_drop_ins_in_systemd_order_and_checks_exact_membership() -> Result<()> {
        let unit = ServiceUnit::parse(r"worker@host\x2dgroup.service")?;
        let output = r#"Id=worker@group.service
Names=worker@group.service "worker@host\\x2dgroup.service"
FragmentPath=/lib/systemd/system/worker@.service
DropInPaths="/run/worker overrides/10-initial.conf" "/etc/worker@.service.d/90-admin's café \$1.conf"
"#;
        let details = parse(&unit, output.as_bytes())?;
        let first = "/run/worker overrides/10-initial.conf";
        let second = "/etc/worker@.service.d/90-admin's café $1.conf";
        let paths = details.drop_in_paths.as_ref().unwrap();
        assert_eq!(paths, &[first, second]);
        assert_eq!(
            details.configuration_location(second),
            Some(("/etc/worker@.service.d", "90-admin's café $1.conf"))
        );
        assert_eq!(details.configuration_location("/etc/other.conf"), None);
        assert_eq!(parse_drop_ins(""), Some(Vec::new()));
        for malformed in [
            "/run/invalid name.conf",
            "\"/run/unfinished.conf",
            "/run/duplicate.conf /run/duplicate.conf",
            "/run/not-a-drop-in.service",
        ] {
            assert!(parse_drop_ins(malformed).is_none(), "{malformed:?}");
        }
        Ok(())
    }
}
