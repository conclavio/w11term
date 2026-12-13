use super::{
    Activations, QUERY_DEADLINE, SystemdTimer, Target, TimerControlTarget, TimerUnit,
    UnitFileAction, activations, inspector_query, triage, validate_timer_name,
};
use crate::ssh::health::services::{inspect::parse_drop_ins, parse_unit_name_list};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, HashSet};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../../../health-systemd-timer-details.sh");
const MAX_OUTPUT: usize = 64 * 1024;
const MAX_RULES: usize = 256;
const MARKER: &str = "\n--w11term-timer-properties--\n";

pub struct SystemdTimerDetails {
    pub timer: SystemdTimer,
    pub description: Option<String>,
    pub load: Option<String>,
    pub active: Option<String>,
    pub sub: Option<String>,
    pub result: Option<String>,
    pub rules: Vec<(String, String)>,
    pub accuracy: Option<String>,
    pub randomized_delay: Option<String>,
    pub persistent: Option<bool>,
    pub wake_system: Option<bool>,
    pub on_clock_change: Option<bool>,
    pub on_timezone_change: Option<bool>,
    pub unit_state: Option<String>,
    pub unit_file: Option<String>,
    pub drop_in_paths: Option<Vec<String>>,
}

impl SystemdTimerDetails {
    pub fn calendar_rules(&self) -> impl Iterator<Item = &str> {
        let mut seen = HashSet::new();
        self.rules
            .iter()
            .filter_map(move |(directive, expression)| {
                (directive == "OnCalendar" && seen.insert(expression.as_str()))
                    .then_some(expression.as_str())
            })
    }

    pub fn control_target(&self) -> Option<TimerControlTarget> {
        let unit = TimerUnit::parse_instance(&self.timer.name).ok()?;
        Some(TimerControlTarget {
            unit,
            activates: self
                .timer
                .activates
                .iter()
                .map(|item| item.name.clone())
                .collect(),
            enablement_action: UnitFileAction::for_state(
                self.load.as_deref(),
                self.unit_state.as_deref(),
            ),
        })
    }

    pub fn configuration_location<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        super::super::configuration_file_location(
            path,
            self.load.as_deref(),
            self.unit_file.as_deref(),
            self.drop_in_paths.as_deref(),
        )
    }
}

impl Target {
    pub fn systemd_timer_details_blocking(
        self,
        name: &str,
        cancel: oneshot::Receiver<()>,
    ) -> Result<SystemdTimerDetails> {
        inspector_query(self.systemd_timer_details(name), cancel)
    }

    pub(crate) async fn systemd_timer_details(&self, name: &str) -> Result<SystemdTimerDetails> {
        let output = self
            .read_on_connection(
                "SSH systemd timer details",
                command(name)?,
                QUERY_DEADLINE,
                MAX_OUTPUT,
                false,
            )
            .await?;
        parse(name, &output)
    }
}

fn command(name: &str) -> Result<String> {
    validate_timer_name(name)?;
    Ok(format!(
        "/bin/sh -c {} w11term-health-systemd-timer-details {}",
        triage::quote(PROBE),
        triage::quote(name)
    ))
}

fn parse(requested: &str, output: &[u8]) -> Result<SystemdTimerDetails> {
    let text = std::str::from_utf8(output).context("Systemd timer details are not UTF-8")?;
    let (listing, details) = text
        .split_once(MARKER)
        .context("Missing systemd timer details")?;
    let mut scheduled = super::parse(listing.as_bytes())?.into_iter();
    let mut properties = BTreeMap::new();
    let mut rules = Vec::new();
    for line in details.lines().filter(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once('=')
            .context("Invalid systemd timer property")?;
        if matches!(key, "TimersCalendar" | "TimersMonotonic") {
            if !value.is_empty() {
                ensure!(rules.len() < MAX_RULES, "Too many systemd timer rules");
                rules.push(parse_rule(key, value)?);
            }
        } else {
            ensure!(
                properties.insert(key, value).is_none(),
                "Duplicate systemd timer property"
            );
        }
    }
    let property = |name| {
        properties
            .get(name)
            .copied()
            .filter(|value| !value.is_empty())
    };
    ensure!(
        property("Id") == Some(requested)
            && property("LoadState").is_some_and(|state| state != "not-found"),
        "Systemd no longer reports the selected timer"
    );
    let timer = match (scheduled.next(), scheduled.next()) {
        (Some(timer), None) if timer.name == requested => timer,
        (None, None) => SystemdTimer {
            activates: activations(Some(Activations::Names(parse_unit_name_list(
                property("Triggers").unwrap_or_default(),
                "Invalid activated unit name",
            )?)))?,
            ..SystemdTimer::outside_schedule(requested.to_owned())
        },
        _ => anyhow::bail!("Systemd no longer reports the selected timer"),
    };
    let string = |name| property(name).map(str::to_owned);
    let boolean = |name| match property(name)? {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    Ok(SystemdTimerDetails {
        timer,
        description: string("Description"),
        load: string("LoadState"),
        active: string("ActiveState"),
        sub: string("SubState"),
        result: string("Result"),
        rules,
        accuracy: string("AccuracyUSec"),
        randomized_delay: string("RandomizedDelayUSec"),
        persistent: boolean("Persistent"),
        wake_system: boolean("WakeSystem"),
        on_clock_change: boolean("OnClockChange"),
        on_timezone_change: boolean("OnTimezoneChange"),
        unit_state: string("UnitFileState"),
        unit_file: string("FragmentPath"),
        drop_in_paths: parse_drop_ins(property("DropInPaths").unwrap_or_default()),
    })
}

fn parse_rule(property: &str, value: &str) -> Result<(String, String)> {
    // systemctl prints a separate property line for each scheduling rule.
    let (directive, expression) = value
        .strip_prefix("{ ")
        .and_then(|value| value.strip_suffix(" }"))
        .and_then(|value| value.split_once(" ; next_elapse="))
        .and_then(|(rule, _)| rule.split_once('='))
        .filter(|(_, expression)| !expression.is_empty())
        .context("Invalid systemd timer rule")?;
    let directive = match (property, directive) {
        ("TimersCalendar", "OnCalendar") => "OnCalendar".into(),
        ("TimersMonotonic", directive) => {
            let name = directive
                .strip_suffix("USec")
                .filter(|name| {
                    name.starts_with("On") && name.bytes().all(|byte| byte.is_ascii_alphabetic())
                })
                .context("Invalid monotonic timer rule")?;
            format!("{name}Sec")
        }
        _ => anyhow::bail!("Invalid systemd calendar rule"),
    };
    Ok((directive, expression.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INPUT: &str = concat!(
        "[{\"unit\":\"cache.timer\",\"next\":1782864300000000,\"last\":1767225900000000,\"activates\":[\"cache.service\"]}]\n",
        "\n--w11term-timer-properties--\n",
        "Id=cache.timer\nLoadState=loaded\nActiveState=active\nSubState=waiting\nResult=success\nPersistent=yes\n",
        "TimersCalendar={ OnCalendar=Mon *-*-* 04:00:00 America/Los_Angeles ; next_elapse=n/a }\n",
        "TimersCalendar={ OnCalendar=Sat *-*-* 05:00:00 ; next_elapse=n/a }\n",
        "TimersMonotonic={ OnBootUSec=5min ; next_elapse=1h }\n",
        "DropInPaths='/etc/systemd/system/cache.timer.d/10 schedule.conf'\n",
    );

    #[test]
    fn reads_multiple_rules_and_keeps_absolute_times_separate() -> Result<()> {
        let details = parse("cache.timer", INPUT.as_bytes())?;
        assert_eq!(details.timer.next.unwrap().timestamp(), 1_782_864_300);
        assert_eq!(details.timer.last.unwrap().timestamp(), 1_767_225_900);
        assert_eq!(
            details.timer.activates[0].service.as_ref().unwrap().name(),
            "cache.service"
        );
        assert_eq!(details.persistent, Some(true));
        assert_eq!(
            details.rules,
            [
                (
                    "OnCalendar".into(),
                    "Mon *-*-* 04:00:00 America/Los_Angeles".into()
                ),
                ("OnCalendar".into(), "Sat *-*-* 05:00:00".into()),
                ("OnBootSec".into(), "5min".into()),
            ]
        );
        assert_eq!(
            details.drop_in_paths.unwrap(),
            ["/etc/systemd/system/cache.timer.d/10 schedule.conf"]
        );
        Ok(())
    }

    #[test]
    fn inspects_an_installed_timer_outside_the_loaded_schedule() -> Result<()> {
        let input = concat!(
            "[]\n--w11term-timer-properties--\n",
            "Id=backup.timer\nLoadState=loaded\nActiveState=inactive\nUnitFileState=disabled\n",
            "Triggers=backup.service backup.target\n",
            "TimersCalendar={ OnCalendar=Mon *-*-* 02:00:00 UTC ; next_elapse=n/a }\n",
        );
        let details = parse("backup.timer", input.as_bytes())?;
        assert!(!details.timer.listed_by_manager);
        assert!(details.timer.next.is_none() && details.timer.last.is_none());
        assert_eq!(details.timer.activates[0].name, "backup.service");
        assert_eq!(details.unit_state.as_deref(), Some("disabled"));
        assert_eq!(details.rules[0].0, "OnCalendar");
        let removed = input.replace("LoadState=loaded", "LoadState=not-found");
        assert!(parse("backup.timer", removed.as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn preserves_escaped_targets_outside_the_loaded_schedule() -> Result<()> {
        let prefix = concat!(
            "[]\n--w11term-timer-properties--\n",
            "Id=backup.timer\nLoadState=loaded\nUnitFileState=disabled\nTriggers=",
        );
        let expected = ["backup.target", r"worker@a\x2db.service"];
        for targets in [
            r"backup.target worker@a\x2db.service",
            r#""worker@a\\x2db.service" backup.target worker@a\x2db.service"#,
        ] {
            let input = format!("{prefix}{targets}\n");
            let details = parse("backup.timer", input.as_bytes())?;
            assert_eq!(details.control_target().unwrap().activates(), expected);
            assert_eq!(
                details.timer.activates[1].service.as_ref().unwrap().name(),
                expected[1]
            );
        }
        for malformed in [
            r#""worker@a\x2db.service""#,
            r#""worker@a\\x2db.service"#,
            r#"worker""@a\x2db.service"#,
        ] {
            let input = format!("{prefix}{malformed}\n");
            assert!(
                parse("backup.timer", input.as_bytes()).is_err(),
                "{malformed}"
            );
        }
        Ok(())
    }

    #[test]
    fn offers_persistent_installation_changes_for_ordinary_unit_files_only() -> Result<()> {
        let mut details = parse("cache.timer", INPUT.as_bytes())?;
        for (file_state, action) in [
            ("disabled", Some(UnitFileAction::Enable)),
            ("enabled", Some(UnitFileAction::Disable)),
            ("enabled-runtime", None),
            ("linked", None),
            ("static", None),
            ("alias", None),
            ("masked", None),
            ("transient", None),
        ] {
            details.unit_state = Some(file_state.into());
            assert_eq!(
                details.control_target().unwrap().enablement_action(),
                action
            );
        }
        details.unit_state = Some("disabled".into());
        details.load = Some("error".into());
        assert_eq!(details.control_target().unwrap().enablement_action(), None);
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_and_mismatched_details() {
        assert!(command("*.timer").is_err());
        assert!(command("cache.service").is_err());
        assert!(parse("other.timer", INPUT.as_bytes()).is_err());
        assert!(
            parse(
                "cache.timer",
                INPUT.replace("Id=cache.timer", "Id=other.timer").as_bytes()
            )
            .is_err()
        );
        assert!(
            parse(
                "cache.timer",
                format!("{INPUT}\nId=cache.timer\n").as_bytes()
            )
            .is_err()
        );
    }

    #[test]
    fn resolves_only_configuration_paths_reported_for_the_timer() -> Result<()> {
        let input = format!("{INPUT}FragmentPath=/etc/systemd/system/cache.timer\n");
        let mut details = parse("cache.timer", input.as_bytes())?;
        assert_eq!(
            details.configuration_location("/etc/systemd/system/cache.timer"),
            Some(("/etc/systemd/system", "cache.timer")),
        );
        assert_eq!(
            details.configuration_location("/etc/systemd/system/cache.timer.d/10 schedule.conf"),
            Some(("/etc/systemd/system/cache.timer.d", "10 schedule.conf")),
        );
        assert_eq!(
            details.configuration_location("/etc/systemd/system/cache.service"),
            None
        );
        assert_eq!(
            details.configuration_location("/etc/systemd/system/../system/cache.timer"),
            None
        );
        details.load = Some("masked".into());
        assert_eq!(
            details.configuration_location("/etc/systemd/system/cache.timer"),
            None
        );
        Ok(())
    }
}
