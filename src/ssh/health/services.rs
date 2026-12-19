use super::{
    ChangeOutcome, ControlAction, JournalBootId, JournalSnapshot, LogFollow, LogRange, Target,
    snapshot_tail, triage,
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, num::NonZeroU32, time::Duration};
use tokio::sync::oneshot;

mod dependencies;
mod enablement;
mod inspect;
mod journal_units;
mod runs;
mod timers;
pub use dependencies::ServiceDependency;
pub use enablement::{ServiceEnablement, UnitFileAction};
pub use inspect::{MainExit, ServiceDetails};
pub use journal_units::JournalServices;
pub use runs::ServiceRunList;
pub use timers::{
    SystemdTimer, SystemdTimerDetails, SystemdTimerList, TimerAction, TimerControlTarget, TimerUnit,
};

const PROBE: &str = include_str!("../health-services.sh");
const PROCESS_SERVICE_PROBE: &str = concat!(
    "# w11term-health-process-service-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-service.sh"),
);
const HEADER: &str = "w11term-systemd-services-v1";
const MAX_SERVICES: usize = 4096;
const QUERY_DEADLINE: Duration = Duration::from_secs(7);
pub const JOURNAL_LINES: usize = 200;

fn configuration_file_location<'a>(
    path: &'a str,
    load: Option<&str>,
    unit_file: Option<&str>,
    drop_in_paths: Option<&[String]>,
) -> Option<(&'a str, &'a str)> {
    if load == Some("masked")
        || path == "/dev/null"
        || path.contains('\\')
        || crate::profiles::bookmark_directory(path)? != path
        || !(unit_file == Some(path)
            || drop_in_paths.is_some_and(|paths| paths.iter().any(|file| file == path)))
    {
        return None;
    }
    let (parent, name) = path.rsplit_once('/')?;
    let parent = if parent.is_empty() { "/" } else { parent };
    (!name.trim().is_empty()).then_some((parent, name))
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ServiceUnit(String);

fn unit_name_syntax(name: &str) -> bool {
    name.len() <= 255
        && name.rsplit_once('.').is_some_and(|(stem, suffix)| {
            !stem.is_empty() && !stem.starts_with('@') && !suffix.is_empty()
        })
        && name
            .bytes()
            .all(|part| part.is_ascii_alphanumeric() || b":-_.@\\".contains(&part))
}

fn parse_unit_name_list(value: &str, error: &'static str) -> Result<Vec<String>> {
    // Older systemctl versions print raw names. Newer versions double the
    // backslashes inside quoted names. Only remove that outer quoting layer.
    value
        .split_ascii_whitespace()
        .map(|word| {
            let name = match word
                .strip_prefix('"')
                .and_then(|word| word.strip_suffix('"'))
            {
                Some(quoted) => {
                    ensure!(quoted.split(r"\\").all(|part| !part.contains('\\')), error);
                    quoted.replace(r"\\", r"\")
                }
                None => word.to_owned(),
            };
            ensure!(unit_name_syntax(&name), error);
            Ok(name)
        })
        .collect()
}

impl ServiceUnit {
    pub(super) fn parse(name: &str) -> Result<Self> {
        ensure!(
            name.ends_with(".service") && unit_name_syntax(name),
            "Invalid systemd service name"
        );
        Ok(Self(name.into()))
    }

    pub fn parse_instance(name: &str) -> Result<Self> {
        let unit = Self::parse(name)?;
        ensure!(
            unit.has_journal(),
            "Select a specific systemd service instance"
        );
        Ok(unit)
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn has_journal(&self) -> bool {
        !self.0.ends_with("@.service")
    }

    /// Two independent, editable checks for the system service shown in Health.
    /// Never copy descriptions, status text or a unit's configured commands.
    pub fn scratchpad_checks(&self) -> Option<[String; 2]> {
        if !self.has_journal() {
            return None;
        }
        let unit = triage::quote(self.name());
        Some([
            format!(
                "systemctl --system --no-pager show -p Id,ActiveState,SubState,Result,MainPID,ExecMainCode,ExecMainStatus,NRestarts,ActiveEnterTimestamp,InactiveEnterTimestamp -- {unit}"
            ),
            format!("journalctl --system --no-pager -n 60 -o short-iso-precise --unit={unit}"),
        ])
    }

    fn change_command(&self, action: ControlAction) -> Result<String> {
        ensure!(self.has_journal(), "Select a specific service instance");
        Ok(format!(
            "LC_ALL=C SYSTEMD_COLORS=0 systemctl --system --no-ask-password --no-pager {} -- {}",
            action.verb(),
            triage::quote(self.name()),
        ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HostJournal {
    System,
    Kernel,
}

impl HostJournal {
    pub const OPTIONS: [Self; 2] = [Self::System, Self::Kernel];

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System journal",
            Self::Kernel => "Kernel journal",
        }
    }

    pub fn journal(self, filter: &JournalFilter) -> Journal<'_> {
        match self {
            Self::System => Journal::System(filter),
            Self::Kernel => Journal::Kernel(filter),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Journal<'a> {
    System(&'a JournalFilter),
    Kernel(&'a JournalFilter),
    Service(&'a ServiceUnit, &'a JournalFilter),
    Timer(&'a TimerUnit, &'a JournalFilter),
    Invocation(&'a ServiceUnit, &'a InvocationId, &'a JournalFilter),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct InvocationId(String);

impl InvocationId {
    pub(super) fn parse(value: &str) -> Option<Self> {
        (value.len() == 32
            && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            && value.bytes().any(|byte| byte != b'0'))
        .then(|| Self(value.to_ascii_lowercase()))
    }

    pub fn parse_pair(ids: [&str; 2], same_source: bool) -> Result<[Self; 2]> {
        let [before, after] = ids;
        let before = Self::parse(before).context("Invalid Before systemd invocation ID")?;
        let after = Self::parse(after).context("Invalid After systemd invocation ID")?;
        ensure!(
            !same_source || before != after,
            "Choose two distinct invocation IDs when the pane, service, and capture window match"
        );
        Ok([before, after])
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct JournalFilter {
    pub severity: JournalSeverity,
    pub boot: Option<JournalBootId>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum JournalSeverity {
    #[default]
    All,
    Notice,
    Warning,
    Error,
    Critical,
}

impl JournalSeverity {
    pub const OPTIONS: [Self; 5] = [
        Self::All,
        Self::Notice,
        Self::Warning,
        Self::Error,
        Self::Critical,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All severities",
            Self::Notice => "Notices and above",
            Self::Warning => "Warnings and above",
            Self::Error => "Errors and above",
            Self::Critical => "Critical and above",
        }
    }

    pub(crate) fn is_all(&self) -> bool {
        *self == Self::All
    }

    fn filter(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Notice => " --priority=notice",
            Self::Warning => " --priority=warning",
            Self::Error => " --priority=err",
            Self::Critical => " --priority=crit",
        }
    }
}

impl<'a> Journal<'a> {
    fn filter(self) -> &'a JournalFilter {
        match self {
            Self::System(filter)
            | Self::Kernel(filter)
            | Self::Service(_, filter)
            | Self::Timer(_, filter)
            | Self::Invocation(_, _, filter) => filter,
        }
    }

    pub(super) fn new_entries_command(self) -> Result<String> {
        ensure!(
            self.filter().boot.is_none(),
            "Waiting for new journal entries cannot select a boot"
        );
        self.query("exec env ", "--lines=0 --follow")
    }

    fn command(self, follow: bool) -> Result<String> {
        ensure!(
            !follow || self.filter().boot.is_none(),
            "Live follow requires all journal boots"
        );
        let (exec, follow) = if follow {
            ("exec env ", " --follow")
        } else {
            ("", "")
        };
        self.query(exec, &format!("--lines={JOURNAL_LINES}{follow}"))
    }

    fn query(self, exec: &str, options: &str) -> Result<String> {
        let mut restriction = match self {
            Self::System(_) | Self::Kernel(_) => "--system".to_owned(),
            Self::Timer(unit, _) => format!("--system --unit={}", triage::quote(unit.name())),
            Self::Service(unit, _) | Self::Invocation(unit, ..) => {
                ensure!(
                    unit.has_journal(),
                    "Select a running or installed service instance"
                );
                let system = if matches!(self, Self::Invocation(..)) {
                    "--system "
                } else {
                    ""
                };
                format!("{system}--unit={}", triage::quote(unit.name()))
            }
        };
        let filter = self.filter();
        restriction.push_str(filter.severity.filter());
        if let Some(boot) = &filter.boot {
            restriction.push_str(" --boot=");
            restriction.push_str(boot.as_str());
        }
        if matches!(self, Self::Kernel(_)) {
            // --dmesg implicitly selects the current boot.
            restriction.push_str(" -- _TRANSPORT=kernel");
        }
        if let Self::Invocation(_, invocation, _) = self {
            // Field matches also work before systemd 257 added --invocation.
            let id = invocation.as_str();
            restriction.push_str(&format!(
                " -- _SYSTEMD_INVOCATION_ID={id} + OBJECT_SYSTEMD_INVOCATION_ID={id} + INVOCATION_ID={id} + USER_INVOCATION_ID={id}"
            ));
        }
        Ok(format!(
            "{exec}LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso {options} {restriction}"
        ))
    }

    fn operation(self, history: bool) -> &'static str {
        match (self, history) {
            (Self::System(_), false) => "SSH system journal",
            (Self::System(_), true) => "SSH system journal history",
            (Self::Kernel(_), false) => "SSH kernel journal",
            (Self::Kernel(_), true) => "SSH kernel journal history",
            (Self::Service(..), false) => "SSH service journal",
            (Self::Service(..), true) => "SSH service journal history",
            (Self::Timer(..), false) => "SSH timer journal",
            (Self::Timer(..), true) => "SSH timer journal history",
            (Self::Invocation(..), false) => "SSH service invocation journal",
            (Self::Invocation(..), true) => "SSH service invocation journal history",
        }
    }
}

#[derive(Debug)]
pub struct RuntimeState {
    pub started_us: Option<u64>,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Debug)]
pub struct Service {
    pub unit: ServiceUnit,
    pub runtime: Option<RuntimeState>,
    pub installed: Option<String>,
}

impl Service {
    pub fn failed(&self) -> bool {
        self.runtime
            .as_ref()
            .is_some_and(|runtime| runtime.active == "failed")
    }
}

impl Target {
    pub fn services_blocking(self, cancel: oneshot::Receiver<()>) -> Result<Vec<Service>> {
        let command = format!("/bin/sh -c {}", triage::quote(PROBE));
        let bytes = self.read_blocking(
            "SSH systemd services",
            command,
            QUERY_DEADLINE,
            768 * 1024,
            cancel,
        )?;
        parse(&bytes)
    }

    pub fn service_journal_blocking(
        self,
        unit: ServiceUnit,
        cancel: oneshot::Receiver<()>,
    ) -> Result<String> {
        self.journal_blocking(Journal::Service(&unit, &JournalFilter::default()), cancel)
    }

    pub fn process_service_blocking(
        self,
        pid: NonZeroU32,
        start_ticks: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ServiceUnit> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-service {pid} {start_ticks}",
            triage::quote(PROCESS_SERVICE_PROBE),
        );
        let output = self.read_blocking(
            "Resolve SSH process service",
            command,
            QUERY_DEADLINE,
            4096,
            cancel,
        )?;
        parse_process_service(&output)
    }

    pub fn journal_blocking(
        self,
        journal: Journal<'_>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<String> {
        Ok(self.journal_snapshot_blocking(journal, cancel)?.text)
    }

    pub fn journal_snapshot_blocking(
        self,
        journal: Journal<'_>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<JournalSnapshot> {
        let operation = journal.operation(false);
        let command = journal.command(false)?;
        crate::ssh::NETWORK.block_on(async move {
            let mut output = snapshot_tail::Tail::new(snapshot_tail::RETAINED_BYTES, None, false);
            let read = self.read_on_connection_into(
                operation,
                command,
                QUERY_DEADLINE,
                snapshot_tail::WIRE_BYTES,
                false,
                &mut output,
            );
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("{operation} was canceled"),
                result = read => result?,
            }
            Ok(output.finish())
        })
    }

    pub fn service_log_range_blocking(
        self,
        unit: ServiceUnit,
        range: LogRange,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<std::fs::File> {
        self.journal_range_blocking(
            Journal::Service(&unit, &JournalFilter::default()),
            range,
            cancel,
        )
    }

    pub fn journal_range_blocking(
        self,
        journal: Journal<'_>,
        range: LogRange,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<std::fs::File> {
        self.read_log_range(
            journal.operation(true),
            journal.query("", &range.journal_options())?,
            cancel,
            false,
        )
    }

    pub fn follow_service_journal(self, unit: ServiceUnit) -> Result<LogFollow> {
        self.follow_journal(Journal::Service(&unit, &JournalFilter::default()))
    }

    pub fn follow_journal(self, journal: Journal<'_>) -> Result<LogFollow> {
        Ok(self.follow_log(journal.operation(false), journal.command(true)?, false))
    }

    pub fn change_service_blocking(
        self,
        unit: ServiceUnit,
        action: ControlAction,
    ) -> ChangeOutcome {
        match unit.change_command(action) {
            Ok(command) => self.change_blocking(command),
            Err(error) => ChangeOutcome::NotSent(error.to_string()),
        }
    }
}

fn parse_process_service(bytes: &[u8]) -> Result<ServiceUnit> {
    let value = std::str::from_utf8(bytes)?
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("s ")
        .context("Systemd did not return a service name")?;
    let name: String = serde_json::from_str(value).context("Reading the systemd unit name")?;
    let user_manager = name
        .strip_prefix("user@")
        .and_then(|instance| instance.strip_suffix(".service"))
        .is_some_and(|uid| uid.parse::<u32>().is_ok());
    ensure!(
        name.ends_with(".service") && !user_manager,
        "This process does not belong to a system service"
    );
    let unit = ServiceUnit::parse(&name)?;
    ensure!(unit.has_journal(), "Select a specific service instance");
    Ok(unit)
}

fn parse(bytes: &[u8]) -> Result<Vec<Service>> {
    let output = String::from_utf8_lossy(bytes);
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER) && lines.next() == Some("loaded"),
        "Missing systemd service list header"
    );
    let mut services: BTreeMap<String, Service> = BTreeMap::new();
    let mut starts = false;
    for line in lines.by_ref() {
        if line == "installed" {
            return parse_installed(lines, services);
        }
        if line == "starts" {
            starts = true;
            continue;
        }
        if starts {
            // Units can appear or disappear between the two systemd queries.
            if let Some((name, stamp)) = line.split_once(' ')
                && let Some(state) = services.get_mut(name).and_then(|s| s.runtime.as_mut())
            {
                state.started_us = stamp.parse().ok().filter(|&t| t > 0);
            }
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = line.split_ascii_whitespace();
        let unit = ServiceUnit::parse(fields.next().context("Missing loaded service name")?)?;
        let mut required = || {
            fields
                .next()
                .map(str::to_owned)
                .context("Incomplete systemd service state")
        };
        let runtime = RuntimeState {
            started_us: None,
            load: required()?,
            active: required()?,
            sub: required()?,
            description: fields.collect::<Vec<_>>().join(" "),
        };
        let entry = Service {
            unit: unit.clone(),
            runtime: Some(runtime),
            installed: None,
        };
        ensure!(
            services.insert(unit.0, entry).is_none(),
            "Duplicate systemd service name"
        );
        ensure!(services.len() <= MAX_SERVICES, "Too many systemd services");
    }
    anyhow::bail!("Missing systemd installed service list")
}

fn parse_installed(
    mut lines: std::str::Lines<'_>,
    mut services: BTreeMap<String, Service>,
) -> Result<Vec<Service>> {
    for line in lines.by_ref() {
        if line == "end" {
            ensure!(
                lines.next().is_none(),
                "Unexpected data after systemd service list"
            );
            let mut result: Vec<_> = services.into_values().collect();
            result.sort_by_key(|service| !service.failed());
            return Ok(result);
        }
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = line.split_ascii_whitespace();
        let unit = ServiceUnit::parse(fields.next().context("Missing installed service name")?)?;
        let state = fields.next().context("Missing systemd enablement state")?;
        let entry = services.entry(unit.0.clone()).or_insert(Service {
            unit,
            runtime: None,
            installed: None,
        });
        ensure!(
            entry.installed.replace(state.into()).is_none(),
            "Duplicate installed service name"
        );
        ensure!(services.len() <= MAX_SERVICES, "Too many systemd services");
    }
    anyhow::bail!("Systemd service list ended early")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratchpad_checks_keep_one_literal_service_and_bound_the_journal() -> Result<()> {
        for name in [r"worker@host\x2dgroup.service", "-worker.service"] {
            let [state, journal] = ServiceUnit::parse_instance(name)?
                .scratchpad_checks()
                .unwrap();
            assert!(state.starts_with("systemctl --system --no-pager show -p Id,"));
            assert!(state.ends_with(&format!(" -- '{name}'")));
            assert_eq!(
                journal,
                format!(
                    "journalctl --system --no-pager -n 60 -o short-iso-precise --unit='{name}'"
                )
            );
            for check in [state, journal] {
                crate::ssh::ReviewedCheck::validate(&check)?;
            }
        }
        assert!(
            ServiceUnit::parse("worker@.service")?
                .scratchpad_checks()
                .is_none()
        );
        for name in [
            "bad*.service",
            "bad'name.service",
            "bad;id.service",
            "bad\nid.service",
        ] {
            assert!(ServiceUnit::parse_instance(name).is_err());
        }
        Ok(())
    }

    #[test]
    fn process_lookup_accepts_one_literal_service_instance() -> Result<()> {
        let unit = parse_process_service(br#"s "worker@host\\x2dgroup.service""#)?;
        assert_eq!(unit.name(), r"worker@host\x2dgroup.service");
        for invalid in [
            r#"s "session-8.scope""#,
            r#"s "user@1000.service""#,
            r#"s "worker@.service""#,
            r#"s "worker*.service""#,
            r#"s "evil;run.service""#,
            r#"o "/org/freedesktop/systemd1/unit/a_2eservice""#,
            "s \"a.service\"\ns \"b.service\"",
        ] {
            assert!(
                parse_process_service(invalid.as_bytes()).is_err(),
                "{invalid}"
            );
        }
        Ok(())
    }

    #[test]
    fn changes_one_literal_service_instance_with_a_fixed_systemctl_verb() -> Result<()> {
        let unit = ServiceUnit::parse(r"worker@host\x2dgroup.service")?;
        for (action, word) in ControlAction::ALL
            .into_iter()
            .zip(["start", "stop", "restart"])
        {
            assert_eq!(
                unit.change_command(action)?,
                format!(
                    r"LC_ALL=C SYSTEMD_COLORS=0 systemctl --system --no-ask-password --no-pager {word} -- 'worker@host\x2dgroup.service'"
                ),
            );
        }
        assert!(
            ServiceUnit::parse("worker@.service")?
                .change_command(ControlAction::Start)
                .is_err()
        );
        assert!(ServiceUnit::parse("worker@*.service").is_err());
        assert!(ServiceUnit::parse("worker;command.service").is_err());
        Ok(())
    }

    #[test]
    fn combines_installed_and_loaded_units_with_failed_services_first() -> Result<()> {
        let rows = parse(
            concat!(
                "w11term-systemd-services-v1\nloaded\n",
                "z.service loaded failed failed Unavailable service\n",
                "a.service loaded active running Worker process\n",
                "transient.service loaded inactive dead\n",
                "starts\na.service 56893478912\ntransient.service 0\nunknown.service 45\n",
                "installed\na.service enabled enabled\nworker@.service disabled\nend\n",
            )
            .as_bytes(),
        )?;
        assert_eq!(
            rows.iter().map(|row| row.unit.name()).collect::<Vec<_>>(),
            [
                "z.service",
                "a.service",
                "transient.service",
                "worker@.service"
            ]
        );
        assert_eq!(rows[1].installed.as_deref(), Some("enabled"));
        assert_eq!(
            rows[1].runtime.as_ref().unwrap().started_us,
            Some(56893478912)
        );
        assert_eq!(rows[2].runtime.as_ref().unwrap().started_us, None);
        assert!(rows[2].installed.is_none());
        assert!(rows[3].runtime.is_none());
        assert!(!rows[3].unit.has_journal());
        assert!(parse(b"w11term-systemd-services-v1\nloaded\ninstalled\n").is_err());
        Ok(())
    }

    #[test]
    fn journal_uses_one_exact_unit_with_no_glob_or_shell_arguments() -> Result<()> {
        for name in [
            "*.service",
            "a;id.service",
            "foo bar.service",
            "/etc/a.service",
            "foo.timer",
        ] {
            assert!(ServiceUnit::parse(name).is_err());
        }
        let unit = ServiceUnit::parse(r"worker@mount\x2dapp.service")?;
        assert!(
            Journal::Service(&unit, &JournalFilter::default())
                .command(false)?
                .ends_with(r"--unit='worker@mount\x2dapp.service'")
        );
        Ok(())
    }

    #[test]
    fn timer_journal_keeps_the_exact_system_unit_in_every_query() -> Result<()> {
        for name in ["worker@.timer", "*.timer", "worker.service", "/tmp/a.timer"] {
            assert!(TimerUnit::parse_instance(name).is_err());
        }
        let unit = TimerUnit::parse_instance(r"worker@mount\x2dapp.timer")?;
        let filter = JournalFilter {
            severity: JournalSeverity::Warning,
            ..JournalFilter::default()
        };
        let journal = Journal::Timer(&unit, &filter);
        let restriction = r"--system --unit='worker@mount\x2dapp.timer' --priority=warning";
        assert!(
            journal
                .command(false)?
                .ends_with(&format!("--lines=200 {restriction}"))
        );
        let follow = journal.command(true)?;
        assert!(follow.starts_with("exec env "));
        assert!(follow.ends_with(&format!("--lines=200 --follow {restriction}")));
        assert!(
            journal
                .query("", "--since=@10 --until=@29.999999")?
                .ends_with(&format!("--since=@10 --until=@29.999999 {restriction}"))
        );
        Ok(())
    }

    #[test]
    fn service_journal_at_a_captured_boot_preserves_the_unit_priority_and_range() -> Result<()> {
        let id = JournalBootId::from_kernel_id("9bad41f7-3825-4cc5-b7e9-28eba53a1615").unwrap();
        let unit = ServiceUnit::parse(r"worker@mount\x2dapp.service")?;
        let filter = JournalFilter {
            severity: JournalSeverity::Error,
            boot: Some(id),
        };
        let journal = Journal::Service(&unit, &filter);
        let restriction = r"--unit='worker@mount\x2dapp.service' --priority=err --boot=9bad41f738254cc5b7e928eba53a1615";
        assert!(journal.command(false)?.ends_with(restriction));
        assert!(
            journal
                .query("", "--since=@10 --until=@29.999999")?
                .ends_with(&format!("--since=@10 --until=@29.999999 {restriction}"))
        );
        assert!(journal.command(true).is_err());
        Ok(())
    }

    #[test]
    fn invocation_journal_pins_all_modes_to_one_id_and_unit() -> Result<()> {
        let unit = ServiceUnit::parse("api.service")?;
        let invocation = InvocationId::parse("ABCDEF0123456789ABCDEF0123456789").unwrap();
        let filter = JournalFilter {
            severity: JournalSeverity::Warning,
            ..JournalFilter::default()
        };
        let journal = Journal::Invocation(&unit, &invocation, &filter);
        let matches = concat!(
            "--system --unit='api.service' --priority=warning -- _SYSTEMD_INVOCATION_ID=abcdef0123456789abcdef0123456789",
            " + OBJECT_SYSTEMD_INVOCATION_ID=abcdef0123456789abcdef0123456789",
            " + INVOCATION_ID=abcdef0123456789abcdef0123456789",
            " + USER_INVOCATION_ID=abcdef0123456789abcdef0123456789",
        );
        assert!(
            journal
                .command(false)?
                .ends_with(&format!("--lines=200 {matches}"))
        );
        let follow = journal.command(true)?;
        assert!(follow.starts_with("exec env "));
        assert!(follow.ends_with(&format!("--lines=200 --follow {matches}")));
        let range = LogRange::new(
            chrono::DateTime::from_timestamp(1_767_225_900, 0).unwrap(),
            chrono::DateTime::from_timestamp(1_767_226_200, 0).unwrap(),
        )?;
        assert!(
            journal
                .query("", &range.journal_options())?
                .ends_with(&format!(
                    "--since=@1767225900 --until=@1767226199.999999 {matches}"
                ))
        );
        let boot = "9bad41f738254cc5b7e928eba53a1615";
        let pinned = JournalFilter {
            boot: Some(JournalBootId::parse(boot)?),
            ..filter
        };
        let journal = Journal::Invocation(&unit, &invocation, &pinned);
        assert!(
            journal
                .query("", &range.journal_options())?
                .ends_with(&matches.replacen(
                    " -- _SYSTEMD_INVOCATION_ID",
                    &format!(" --boot={boot} -- _SYSTEMD_INVOCATION_ID"),
                    1
                ))
        );
        assert!(journal.command(true).is_err());
        Ok(())
    }

    #[test]
    fn system_journal_commands_cover_recent_live_and_absolute_ranges() -> Result<()> {
        let filter = JournalFilter::default();
        let journal = Journal::System(&filter);
        assert!(journal.command(false)?.ends_with("--lines=200 --system"));
        let follow = journal.command(true)?;
        assert!(follow.starts_with("exec env "));
        assert!(follow.ends_with("--lines=200 --follow --system"));
        let range = LogRange::new(
            chrono::DateTime::from_timestamp(1_767_225_900, 0).unwrap(),
            chrono::DateTime::from_timestamp(1_767_226_200, 0).unwrap(),
        )?;
        assert!(
            journal
                .query("", &range.journal_options())?
                .ends_with("--since=@1767225900 --until=@1767226199.999999 --system")
        );
        Ok(())
    }

    #[test]
    fn applies_the_same_priority_threshold_to_every_system_journal_query() -> Result<()> {
        for (severity, level) in [
            (JournalSeverity::Notice, "notice"),
            (JournalSeverity::Warning, "warning"),
            (JournalSeverity::Error, "err"),
            (JournalSeverity::Critical, "crit"),
        ] {
            let filter = JournalFilter {
                severity,
                ..JournalFilter::default()
            };
            let journal = Journal::System(&filter);
            let tail = format!("--system --priority={level}");
            assert!(
                journal
                    .command(false)?
                    .ends_with(&format!("--lines=200 {tail}"))
            );
            assert!(
                journal
                    .command(true)?
                    .ends_with(&format!("--lines=200 --follow {tail}"))
            );
            assert!(
                journal
                    .query("", "--since=@10 --until=@29.999999")?
                    .ends_with(&format!("--since=@10 --until=@29.999999 {tail}"))
            );
        }
        Ok(())
    }

    #[test]
    fn combines_a_stable_boot_id_with_priority_and_the_absolute_time_range() -> Result<()> {
        let boot = "9bad41f738254cc5b7e928eba53a1615";
        let filter = JournalFilter {
            severity: JournalSeverity::Warning,
            boot: Some(JournalBootId::parse(boot)?),
        };
        let query = Journal::System(&filter).query("", "--since=@10 --until=@29.999999")?;
        assert!(query.ends_with(&format!(
            "--since=@10 --until=@29.999999 --system --priority=warning --boot={boot}"
        )));
        Ok(())
    }
}
