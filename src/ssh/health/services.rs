use super::{ChangeOutcome, LogFollow, Target, triage};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../health-services.sh");
const HEADER: &str = "w11term-systemd-services-v1";
const MAX_SERVICES: usize = 4096;
const QUERY_DEADLINE: Duration = Duration::from_secs(7);
pub const JOURNAL_LINES: usize = 200;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceUnit(String);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    pub const ALL: [Self; 3] = [Self::Start, Self::Stop, Self::Restart];

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

impl ServiceUnit {
    fn parse(name: &str) -> Result<Self> {
        ensure!(
            name.len() <= 255
                && name.len() > ".service".len()
                && name.ends_with(".service")
                && name
                    .bytes()
                    .all(|part| { part.is_ascii_alphanumeric() || b":-_.@\\".contains(&part) }),
            "Invalid systemd service name"
        );
        Ok(Self(name.into()))
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn has_journal(&self) -> bool {
        !self.0.ends_with("@.service")
    }

    fn journal_command(&self, follow: bool) -> Result<String> {
        ensure!(
            self.has_journal(),
            "Select a running or installed service instance"
        );
        let (exec, follow) = if follow {
            ("exec env ", " --follow")
        } else {
            ("", "")
        };
        Ok(format!(
            "{exec}LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines={JOURNAL_LINES}{follow} --unit={}",
            triage::quote(self.name())
        ))
    }

    fn change_command(&self, action: ServiceAction) -> Result<String> {
        ensure!(self.has_journal(), "Select a specific service instance");
        Ok(format!(
            "LC_ALL=C SYSTEMD_COLORS=0 systemctl --system --no-ask-password --no-pager {} -- {}",
            action.verb(),
            triage::quote(self.name()),
        ))
    }
}

#[derive(Debug)]
pub struct RuntimeState {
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
        let bytes = self.read_blocking(
            "SSH service journal",
            unit.journal_command(false)?,
            QUERY_DEADLINE,
            256 * 1024,
            cancel,
        )?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn follow_service_journal(self, unit: ServiceUnit) -> Result<LogFollow> {
        Ok(self.follow_log("SSH service journal", unit.journal_command(true)?, false))
    }

    pub fn change_service_blocking(
        self,
        unit: ServiceUnit,
        action: ServiceAction,
    ) -> ChangeOutcome {
        match unit.change_command(action) {
            Ok(command) => self.change_blocking(command),
            Err(error) => ChangeOutcome::NotSent(error.to_string()),
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Service>> {
    let output = String::from_utf8_lossy(bytes);
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER) && lines.next() == Some("loaded"),
        "Missing systemd service list header"
    );
    let mut services = BTreeMap::new();
    for line in lines.by_ref() {
        if line == "installed" {
            return parse_installed(lines, services);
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
    fn changes_one_literal_service_instance_with_a_fixed_systemctl_verb() -> Result<()> {
        let unit = ServiceUnit::parse(r"worker@host\x2dgroup.service")?;
        for (action, word) in ServiceAction::ALL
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
                .change_command(ServiceAction::Start)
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
            unit.journal_command(false)?
                .ends_with(r"--unit='worker@mount\x2dapp.service'")
        );
        Ok(())
    }
}
