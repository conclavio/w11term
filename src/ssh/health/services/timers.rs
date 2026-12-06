use super::{
    ChangeOutcome, ControlAction, QUERY_DEADLINE, ServiceUnit, Target, UnitFileAction, triage,
    unit_name_syntax,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    future::Future,
};
use tokio::sync::oneshot;

mod calendar;
mod details;
pub use details::SystemdTimerDetails;

const PROBE: &str = include_str!("../../health-systemd-timers.sh");
const CONTROL_PROBE: &str = include_str!("../../health-systemd-timer-control.sh");
const MAX_OUTPUT: usize = 512 * 1024;
const MAX_TIMERS: usize = 4096;
const MAX_ACTIVATIONS: usize = 64;
const INSTALLED_MARKER: &str = "\n--w11term-installed-timers--\n";
const INSTALLED_END: &str = "\n--w11term-installed-timers-end--\n";
const INSTALLED_UNAVAILABLE: &str = "\n--w11term-installed-timers-unavailable--\n";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimerUnit(String);

impl TimerUnit {
    pub fn parse_instance(name: &str) -> Result<Self> {
        validate_timer_name(name)?;
        ensure!(
            !name.ends_with("@.timer"),
            "Select a specific systemd timer instance"
        );
        Ok(Self(name.to_owned()))
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimerControlTarget {
    unit: TimerUnit,
    activates: Vec<String>,
    enablement_action: Option<UnitFileAction>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimerAction {
    Runtime(ControlAction),
    Enablement(UnitFileAction),
}

impl TimerAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Runtime(action) => action.label(),
            Self::Enablement(action) => action.label(),
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Runtime(action) => action.verb(),
            Self::Enablement(action) => action.verb(),
        }
    }
}

impl TimerControlTarget {
    pub fn name(&self) -> &str {
        self.unit.name()
    }

    pub fn activates(&self) -> &[String] {
        &self.activates
    }

    pub fn enablement_action(&self) -> Option<UnitFileAction> {
        self.enablement_action
    }

    pub fn allows(&self, action: TimerAction) -> bool {
        match action {
            TimerAction::Runtime(_) => true,
            TimerAction::Enablement(action) => self.enablement_action == Some(action),
        }
    }

    fn command(&self, action: TimerAction) -> String {
        format!(
            "/bin/sh -c {} w11term-health-systemd-timer-control {} {} {}",
            triage::quote(CONTROL_PROBE),
            triage::quote(self.name()),
            action.verb(),
            triage::quote(&self.activates.join("\n")),
        )
    }
}

pub struct SystemdTimer {
    pub name: String,
    pub listed_by_manager: bool,
    pub installed: Option<String>,
    pub next: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub activates: Vec<TimerActivation>,
}

impl SystemdTimer {
    fn outside_schedule(name: String) -> Self {
        Self {
            name,
            listed_by_manager: false,
            installed: None,
            next: None,
            last: None,
            activates: Vec::new(),
        }
    }

    pub fn can_inspect(&self) -> bool {
        !self.name.ends_with("@.timer") && self.installed.as_deref() != Some("alias")
    }

    pub fn activates_service(&self, service: &ServiceUnit) -> bool {
        self.activates
            .iter()
            .any(|activation| activation.service.as_ref() == Some(service))
    }
}

pub struct TimerActivation {
    pub name: String,
    pub service: Option<ServiceUnit>,
}

pub struct SystemdTimerList {
    pub rows: Vec<SystemdTimer>,
    pub installed_complete: bool,
}

impl Target {
    pub fn change_timer_blocking(
        self,
        timer: &TimerControlTarget,
        action: TimerAction,
    ) -> ChangeOutcome {
        if !timer.allows(action) {
            return ChangeOutcome::NotSent(
                "The reviewed timer file state does not allow this change".into(),
            );
        }
        self.change_blocking(timer.command(action))
    }

    pub fn systemd_timers_blocking(
        self,
        include_installed: bool,
        cancel: oneshot::Receiver<()>,
    ) -> Result<SystemdTimerList> {
        inspector_query(self.systemd_timers(include_installed), cancel)
    }

    pub(crate) async fn systemd_timers(&self, include_installed: bool) -> Result<SystemdTimerList> {
        let mode = if include_installed { " installed" } else { "" };
        let output = self
            .read_on_connection(
                "SSH systemd timers",
                format!(
                    "/bin/sh -c {} w11term-health-systemd-timers{mode}",
                    triage::quote(PROBE)
                ),
                QUERY_DEADLINE,
                MAX_OUTPUT,
                false,
            )
            .await?;
        if include_installed {
            parse_inventory(&output)
        } else {
            Ok(SystemdTimerList {
                rows: parse(&output)?,
                installed_complete: false,
            })
        }
    }
}

fn inspector_query<T>(
    query: impl Future<Output = Result<T>>,
    mut cancel: oneshot::Receiver<()>,
) -> Result<T> {
    crate::ssh::NETWORK.block_on(async {
        tokio::select! {
            biased;
            _ = &mut cancel => anyhow::bail!("SSH systemd timer query was canceled"),
            response = query => response,
        }
    })
}

fn parse_inventory(output: &[u8]) -> Result<SystemdTimerList> {
    let text = std::str::from_utf8(output).context("Systemd timer inventory is not UTF-8")?;
    let (schedule, files) = text
        .split_once(INSTALLED_MARKER)
        .context("Missing the installed timer inventory")?;
    let mut rows = parse(schedule.as_bytes())?;
    if files.ends_with(INSTALLED_UNAVAILABLE) {
        return Ok(SystemdTimerList {
            rows,
            installed_complete: false,
        });
    }
    let files = files
        .strip_suffix(INSTALLED_END)
        .context("Incomplete installed timer inventory")?;
    let mut installed = BTreeMap::new();
    for line in files.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_ascii_whitespace();
        let (Some(name), Some(state)) = (fields.next(), fields.next()) else {
            anyhow::bail!("Malformed installed timer row");
        };
        validate_timer_name(name)?;
        ensure!(
            fields.count() <= 1
                && state.len() <= 32
                && state
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "Invalid installed timer state"
        );
        ensure!(
            installed.insert(name, state).is_none(),
            "Duplicate installed timer file"
        );
        ensure!(installed.len() <= MAX_TIMERS, "Too many installed timers");
    }
    for timer in &mut rows {
        timer.installed = installed.remove(timer.name.as_str()).map(str::to_owned);
    }
    ensure!(
        rows.len() + installed.len() <= MAX_TIMERS,
        "Too many systemd timers"
    );
    rows.extend(installed.into_iter().map(|(name, state)| SystemdTimer {
        installed: Some(state.to_owned()),
        ..SystemdTimer::outside_schedule(name.to_owned())
    }));
    Ok(SystemdTimerList {
        rows,
        installed_complete: true,
    })
}

#[derive(Deserialize)]
struct Timer {
    unit: String,
    next: Option<u64>,
    last: Option<u64>,
    activates: Option<Activations>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Activations {
    /// Older systemd versions join multiple units with a comma and space.
    Text(String),
    Names(Vec<String>),
}

fn parse(output: &[u8]) -> Result<Vec<SystemdTimer>> {
    let rows: Vec<Timer> =
        serde_json::from_slice(output).context("Could not read the systemd timer list as JSON")?;
    ensure!(rows.len() <= MAX_TIMERS, "Too many systemd timers");
    let mut seen = HashSet::new();
    let mut timers = Vec::with_capacity(rows.len());
    for row in rows {
        validate_timer_name(&row.unit)?;
        ensure!(seen.insert(row.unit.clone()), "Duplicate systemd timer");
        timers.push(SystemdTimer {
            name: row.unit,
            listed_by_manager: true,
            installed: None,
            next: timestamp(row.next)?,
            last: timestamp(row.last)?,
            activates: activations(row.activates)?,
        });
    }
    timers.sort_by(|left, right| {
        (left.next.is_none(), left.next, &left.name).cmp(&(
            right.next.is_none(),
            right.next,
            &right.name,
        ))
    });
    Ok(timers)
}

fn validate_timer_name(name: &str) -> Result<()> {
    ensure!(
        name.ends_with(".timer") && unit_name_syntax(name),
        "Invalid systemd timer name"
    );
    Ok(())
}

fn timestamp(micros: Option<u64>) -> Result<Option<DateTime<Utc>>> {
    micros
        .filter(|&value| value != 0 && value != u64::MAX)
        .map(|value| {
            DateTime::from_timestamp_micros(i64::try_from(value)?)
                .context("Invalid timer timestamp")
        })
        .transpose()
}

fn activations(value: Option<Activations>) -> Result<Vec<TimerActivation>> {
    let mut names = match value {
        Some(Activations::Text(text)) if !text.is_empty() => {
            text.split(',').map(|name| name.trim().to_owned()).collect()
        }
        Some(Activations::Names(names)) => names,
        _ => Vec::new(),
    };
    ensure!(names.len() <= MAX_ACTIVATIONS, "Too many activated units");
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            ensure!(unit_name_syntax(&name), "Invalid activated unit name");
            Ok(TimerActivation {
                service: ServiceUnit::parse(&name)
                    .ok()
                    .filter(ServiceUnit::has_journal),
                name,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_actions_pin_the_exact_unit_and_reviewed_activations() -> Result<()> {
        let timer = TimerControlTarget {
            unit: TimerUnit::parse_instance(r"worker@mount\x2dapp.timer")?,
            activates: vec!["cache.service".into(), "other.target".into()],
            enablement_action: Some(UnitFileAction::Disable),
        };
        for action in ControlAction::ALL
            .into_iter()
            .map(TimerAction::Runtime)
            .chain([UnitFileAction::Enable, UnitFileAction::Disable].map(TimerAction::Enablement))
        {
            let command = timer.command(action);
            assert!(command.starts_with("/bin/sh -c '# w11term-health-systemd-timer-control-v1"));
            assert!(command.ends_with(&format!(
                " w11term-health-systemd-timer-control 'worker@mount\\x2dapp.timer' {} 'cache.service\nother.target'",
                action.verb(),
            )));
        }
        assert!(timer.allows(TimerAction::Enablement(UnitFileAction::Disable)));
        assert!(!timer.allows(TimerAction::Enablement(UnitFileAction::Enable)));
        assert!(timer.allows(TimerAction::Runtime(ControlAction::Start)));
        assert!(TimerUnit::parse_instance("worker*.timer").is_err());
        assert!(TimerUnit::parse_instance("worker@.timer").is_err());
        Ok(())
    }

    #[test]
    fn joins_installed_enablement_to_the_schedule_and_keeps_unloaded_files() -> Result<()> {
        let schedule =
            r#"[{"unit":"loaded.timer","next":1782864300000000,"activates":["cache.service"]}]"#;
        let files = concat!(
            "z-disabled.timer disabled enabled\n",
            "loaded.timer disabled enabled\n",
            "only-alias.timer alias -\n",
            "worker@.timer disabled enabled\n",
        );
        let output = format!("{schedule}{INSTALLED_MARKER}{files}{INSTALLED_END}");
        let result = parse_inventory(output.as_bytes())?;
        assert!(result.installed_complete);
        assert_eq!(
            result
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            [
                "loaded.timer",
                "only-alias.timer",
                "worker@.timer",
                "z-disabled.timer"
            ]
        );
        let loaded = &result.rows[0];
        assert!(loaded.listed_by_manager && loaded.next.is_some());
        assert_eq!(loaded.installed.as_deref(), Some("disabled"));
        assert!(!result.rows[1].can_inspect() && !result.rows[2].can_inspect());
        let disabled = &result.rows[3];
        assert!(!disabled.listed_by_manager && disabled.can_inspect());
        assert!(
            disabled.next.is_none() && disabled.last.is_none() && disabled.activates.is_empty()
        );
        Ok(())
    }

    #[test]
    fn explicitly_reports_an_unavailable_installed_list_without_using_partial_rows() -> Result<()> {
        let partial = format!("[]{INSTALLED_MARKER}inactive.timer disabled enabled");
        assert!(parse_inventory(partial.as_bytes()).is_err());
        let result = parse_inventory(format!("{partial}{INSTALLED_UNAVAILABLE}").as_bytes())?;
        assert!(!result.installed_complete);
        assert!(result.rows.is_empty());
        let duplicate = format!("{partial}\ninactive.timer enabled -{INSTALLED_END}");
        assert!(parse_inventory(duplicate.as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn reads_calendar_and_elapsed_timer_dates_and_sorts_unscheduled_last() -> Result<()> {
        let rows = parse(br#"[
          {"unit":"off.timer","next":null,"last":0,"activates":null},
          {"unit":"nightly.timer","next":1782864300000000,"last":1767225900000000,"activates":"run.service, other.target"},
          {"unit":"first.timer","next":1782864299000000,"last":null,"activates":["one.service","two.target","one.service"]}
        ]"#)?;
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["first.timer", "nightly.timer", "off.timer"]
        );
        assert_eq!(rows[1].next.unwrap().timestamp(), 1_782_864_300);
        assert_eq!(rows[1].last.unwrap().timestamp(), 1_767_225_900);
        assert_eq!(rows[1].activates[0].name, "other.target");
        assert!(rows[1].activates[0].service.is_none());
        assert_eq!(
            rows[1].activates[1].service.as_ref().unwrap().name(),
            "run.service"
        );
        assert_eq!(rows[0].activates.len(), 2);
        assert!(rows[2].next.is_none() && rows[2].last.is_none() && rows[2].activates.is_empty());
        assert!(parse(b"[]")?.is_empty());
        Ok(())
    }

    #[test]
    fn refuses_unusable_timer_data() {
        assert!(parse(br#"[{"unit":"*.timer","next":0}]"#).is_err());
        assert!(parse(br#"[{"unit":"unit.timer","activates":"*.service"}]"#).is_err());
        assert!(parse(br#"[{"unit":"unit.timer"},{"unit":"unit.timer"}]"#).is_err());
        assert!(parse(br#"[{"unit":"unit.timer","next":"tomorrow"}]"#).is_err());
    }

    #[test]
    fn matches_only_the_exact_activated_service_instance() -> Result<()> {
        let timers = parse(
            br#"[
            {"unit":"backup.timer","activates":["worker@daily.service","worker.target"]},
            {"unit":"other.timer","activates":"worker@daily-extra.service"},
            {"unit":"template.timer","activates":"worker@.service"}
        ]"#,
        )?;
        let service = ServiceUnit::parse("worker@daily.service")?;
        let names = timers
            .iter()
            .filter(|timer| timer.activates_service(&service))
            .map(|timer| timer.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["backup.timer"]);
        let template = ServiceUnit::parse("worker@.service")?;
        assert!(
            !timers
                .iter()
                .any(|timer| timer.activates_service(&template))
        );
        Ok(())
    }
}
