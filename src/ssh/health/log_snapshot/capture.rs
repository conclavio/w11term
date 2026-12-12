//! Snapshots collected on the authenticated pane's sibling SSH channel.
use super::{
    Clock, DOCKER_EVENTS_SOURCE_PREFIX, DOCKER_LOGS_SOURCE_PREFIX, DockerSampleContext, Header,
    MAGIC, Scope,
    text::{TimestampFormat, write_log},
};
use crate::{
    diagnostic_text::{safe_text, ssh_endpoint},
    ssh::health::{
        ContainerEvent, ContainerId, HostJournal, InvocationId, Journal, JournalBootId,
        JournalFilter, JournalSeverity, LogRange, ServiceUnit, Target, TimerUnit, parse_log_time,
    },
};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    fs::File,
    io::{self, BufReader, Seek, Write},
};
use tokio::sync::oneshot;
use wezterm_term::CommandTiming;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Bounds>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub original_timestamps: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Source {
    Journal {
        #[serde(default)]
        severity: JournalSeverity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boot: Option<String>,
    },
    Kernel {
        #[serde(default)]
        severity: JournalSeverity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boot: Option<String>,
    },
    Service {
        unit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invocation: Option<String>,
        #[serde(default, skip_serializing_if = "JournalSeverity::is_all")]
        severity: JournalSeverity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boot: Option<String>,
    },
    Timer {
        unit: String,
        #[serde(default, skip_serializing_if = "JournalSeverity::is_all")]
        severity: JournalSeverity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boot: Option<String>,
    },
    Container {
        id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum JournalChoice {
    System,
    Kernel,
    Service { unit: String },
    Timer { unit: String },
}

impl From<HostJournal> for JournalChoice {
    fn from(scope: HostJournal) -> Self {
        match scope {
            HostJournal::System => Self::System,
            HostJournal::Kernel => Self::Kernel,
        }
    }
}

impl JournalChoice {
    pub fn options(
        &self,
        severity: JournalSeverity,
        boot: Option<JournalBootId>,
        range: Option<LogRange>,
    ) -> Options {
        let boot = boot.map(|boot| boot.as_str().into());
        let source = match self {
            Self::System => Source::Journal { severity, boot },
            Self::Kernel => Source::Kernel { severity, boot },
            Self::Service { unit } => Source::Service {
                unit: unit.clone(),
                invocation: None,
                severity,
                boot,
            },
            Self::Timer { unit } => Source::Timer {
                unit: unit.clone(),
                severity,
                boot,
            },
        };
        Options {
            source,
            range: range.map(Into::into),
            original_timestamps: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    from: i64,
    before: i64,
}

impl Bounds {
    pub fn parse(from: &str, before: &str) -> Result<Self> {
        let from = parse_log_time(from, &Local).context("Invalid start time")?;
        let before = parse_log_time(before, &Local).context("Invalid exclusive end time")?;
        LogRange::new(from, before).map(Self::from)
    }

    pub(crate) fn cover_command(timing: CommandTiming) -> Result<Self> {
        LogRange::cover_command(timing).map(Self::from)
    }

    pub(crate) fn range(self) -> Result<LogRange> {
        LogRange::new(
            DateTime::from_timestamp(self.from, 0).context("Invalid SSH log start time")?,
            DateTime::from_timestamp(self.before, 0).context("Invalid SSH log end time")?,
        )
    }
}

impl From<LogRange> for Bounds {
    fn from(range: LogRange) -> Self {
        let (from, before) = range.bounds();
        Self {
            from: from.timestamp(),
            before: before.timestamp(),
        }
    }
}

enum Destination {
    Host(HostJournal, JournalFilter),
    Service(ServiceUnit, JournalFilter),
    Invocation(ServiceUnit, InvocationId, JournalFilter),
    Timer(TimerUnit, JournalFilter),
    Container(ContainerId),
}

impl Destination {
    fn journal(&self) -> Journal<'_> {
        match self {
            Self::Host(scope, filter) => scope.journal(filter),
            Self::Service(unit, filter) => Journal::Service(unit, filter),
            Self::Invocation(unit, id, filter) => Journal::Invocation(unit, id, filter),
            Self::Timer(unit, filter) => Journal::Timer(unit, filter),
            Self::Container(_) => unreachable!(),
        }
    }
}

impl Source {
    /// Only validated source selectors reach the SSH request. Never include
    /// the caller's match expression. Exclude the default recent backlog.
    pub(crate) fn new_entries_command(&self) -> Result<(String, bool)> {
        match self.destination()? {
            Destination::Container(id) => Ok((id.new_entries_command(), true)),
            other => Ok((other.journal().new_entries_command()?, false)),
        }
    }

    fn destination(&self) -> Result<Destination> {
        let boot_id =
            |boot: &Option<String>| boot.as_deref().map(JournalBootId::parse_input).transpose();
        Ok(match self {
            Self::Journal { severity, boot } | Self::Kernel { severity, boot } => {
                let scope = if matches!(self, Self::Kernel { .. }) {
                    HostJournal::Kernel
                } else {
                    HostJournal::System
                };
                Destination::Host(
                    scope,
                    JournalFilter {
                        severity: *severity,
                        boot: boot_id(boot)?,
                    },
                )
            }
            Self::Service {
                unit,
                invocation,
                severity,
                boot,
            } => {
                let unit = ServiceUnit::parse_instance(unit)?;
                let filter = JournalFilter {
                    severity: *severity,
                    boot: boot_id(boot)?,
                };
                if let Some(id) = invocation {
                    let id = InvocationId::parse(id)
                        .context("Expected a nonzero 32-digit hexadecimal systemd invocation ID")?;
                    Destination::Invocation(unit, id, filter)
                } else {
                    Destination::Service(unit, filter)
                }
            }
            Self::Timer {
                unit,
                severity,
                boot,
            } => Destination::Timer(
                TimerUnit::parse_instance(unit)?,
                JournalFilter {
                    severity: *severity,
                    boot: boot_id(boot)?,
                },
            ),
            Self::Container { id } => Destination::Container(ContainerId::parse(id.clone())?),
        })
    }
}

impl Options {
    pub fn validate(&self) -> Result<()> {
        self.source.destination()?;
        self.range.map(Bounds::range).transpose()?;
        Ok(())
    }
}

pub(crate) struct Snapshot {
    pub(crate) header: Header,
    body: Body,
}

enum Body {
    Text(String),
    Range(File),
}

impl Snapshot {
    pub(crate) fn collect(
        target: Target,
        options: Options,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        let destination = options.source.destination()?;
        let range = options.range.map(Bounds::range).transpose()?;
        Self::collect_destination(
            target,
            destination,
            range,
            options.original_timestamps,
            cancel,
        )
    }

    pub(crate) fn collect_invocation(
        target: Target,
        unit: ServiceUnit,
        invocation: InvocationId,
        severity: JournalSeverity,
        range: Option<LogRange>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        Self::collect_destination(
            target,
            Destination::Invocation(
                unit,
                invocation,
                JournalFilter {
                    severity,
                    ..JournalFilter::default()
                },
            ),
            range,
            false,
            cancel,
        )
    }

    pub(crate) fn collect_container_range(
        target: Target,
        id: ContainerId,
        range: LogRange,
        sample: DockerSampleContext,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        sample.validate_range(range)?;
        let mut snapshot = Self::collect_destination(
            target,
            Destination::Container(id),
            Some(range),
            false,
            cancel,
        )?;
        snapshot.header.docker_sample = Some(sample);
        Ok(snapshot)
    }

    pub(crate) fn collect_container_events(
        target: Target,
        id: ContainerId,
        range: LogRange,
        sample: DockerSampleContext,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        sample.validate_range(range)?;
        let (host, user, port, _) = target.link.verified_endpoint();
        let endpoint = safe_text(&ssh_endpoint(user, host, port));
        let events = target.container_event_range_blocking(id.clone(), range, cancel)?;
        let mut snapshot = Self::from_container_events(endpoint, &id, range, events)?;
        snapshot.header.docker_sample = Some(sample);
        Ok(snapshot)
    }

    fn from_container_events(
        endpoint: String,
        id: &ContainerId,
        range: LogRange,
        mut events: Vec<ContainerEvent>,
    ) -> Result<Self> {
        // The event viewer reads newest first. Comparison uses the first matching line for timing.
        events.reverse();
        events.sort_by_key(|event| event.time);
        let mut body = String::new();
        for event in events {
            let time = event.time.context("Docker event is missing a timestamp")?;
            writeln!(
                body,
                "{} {}",
                time.to_rfc3339_opts(SecondsFormat::AutoSi, true),
                event.description(),
            )?;
        }
        Ok(Self {
            header: Header {
                endpoint,
                source: format!("{DOCKER_EVENTS_SOURCE_PREFIX}{}", id.full()),
                container_id: Some(id.full().into()),
                severity: JournalSeverity::All,
                boot: None,
                watch_round: None,
                docker_sample: None,
                scope: Scope::Range(range),
                clock: Clock::Windows,
                dropped: 0,
                shortened: false,
                body_offset: 0,
            },
            body: Body::Text(body),
        })
    }

    fn header_for(
        target: &Target,
        destination: &Destination,
        scope: Scope,
        original_timestamps: bool,
    ) -> Header {
        let (host, user, port, _) = target.link.verified_endpoint();
        let endpoint = safe_text(&ssh_endpoint(user, host, port));
        let (source, container_id, filter) = match destination {
            Destination::Host(scope, filter) => (scope.label().into(), None, filter.clone()),
            Destination::Service(unit, filter) => (
                format!("Systemd journal for {}", safe_text(unit.name())),
                None,
                filter.clone(),
            ),
            Destination::Invocation(unit, id, filter) => {
                (super::invocation_source(unit, id), None, filter.clone())
            }
            Destination::Timer(unit, filter) => (
                format!("Systemd journal for {}", safe_text(unit.name())),
                None,
                filter.clone(),
            ),
            Destination::Container(id) => (
                format!("{DOCKER_LOGS_SOURCE_PREFIX}{}", id.full()),
                Some(id.full().into()),
                JournalFilter::default(),
            ),
        };
        Header {
            endpoint,
            source,
            container_id,
            severity: filter.severity,
            boot: filter.boot,
            watch_round: None,
            docker_sample: None,
            scope,
            clock: if original_timestamps {
                Clock::Original
            } else {
                Clock::Windows
            },
            dropped: 0,
            shortened: false,
            body_offset: 0,
        }
    }

    pub(crate) fn wait_header(
        target: &Target,
        source: &Source,
        original_timestamps: bool,
    ) -> Result<Header> {
        Ok(Self::header_for(
            target,
            &source.destination()?,
            Scope::Retained,
            original_timestamps,
        ))
    }

    pub(crate) fn from_wait(
        mut header: Header,
        capture: crate::ssh::health::LogFollowSnapshot,
    ) -> Self {
        header.dropped = capture.first;
        header.shortened = capture.shortened;
        let mut text = String::new();
        for line in capture.lines.iter() {
            text.push_str(line);
            text.push('\n');
        }
        Self {
            header,
            body: Body::Text(text),
        }
    }

    fn collect_destination(
        target: Target,
        destination: Destination,
        range: Option<LogRange>,
        original_timestamps: bool,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        let mut header = Self::header_for(
            &target,
            &destination,
            range.map_or(Scope::Recent, Scope::Range),
            original_timestamps,
        );
        let (body, dropped, shortened) = match destination {
            Destination::Container(id) => {
                if let Some(range) = range {
                    let body = target.container_log_range_blocking(id, range, &mut cancel)?;
                    (Body::Range(body), 0, false)
                } else {
                    let recent = target.container_log_snapshot_blocking(id, cancel)?;
                    (Body::Text(recent.text), recent.dropped, recent.shortened)
                }
            }
            destination => {
                let journal = destination.journal();
                if let Some(range) = range {
                    let body = target.journal_range_blocking(journal, range, &mut cancel)?;
                    (Body::Range(body), 0, false)
                } else {
                    let recent = target.journal_snapshot_blocking(journal, cancel)?;
                    (Body::Text(recent.text), recent.dropped, recent.shortened)
                }
            }
        };
        header.dropped = dropped;
        header.shortened = shortened;
        Ok(Self { header, body })
    }

    pub(crate) fn write(&mut self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "{MAGIC}")?;
        self.header
            .write_metadata(&mut output, self.header.clock.label())?;
        writeln!(output)?;
        let timestamps = match self.header.clock {
            Clock::Windows => TimestampFormat::Windows,
            Clock::Original => TimestampFormat::Server,
        };
        match &mut self.body {
            Body::Text(text) => write_log(text.as_bytes(), &mut output, timestamps)?,
            Body::Range(file) => {
                file.rewind()?;
                write_log(BufReader::new(file), &mut output, timestamps)?;
            }
        }
        output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::log_snapshot::text::{leading_timestamp, without_timestamp};
    use serde_json::json;

    #[test]
    fn matched_tail_round_trips_original_line_numbers_blank_rows_and_limits() -> Result<()> {
        let header = Header {
            endpoint: "dev@example:22".into(),
            source: "System journal".into(),
            container_id: None,
            severity: JournalSeverity::All,
            boot: None,
            watch_round: None,
            docker_sample: None,
            scope: Scope::Retained,
            clock: Clock::Original,
            dropped: 0,
            shortened: false,
            body_offset: 0,
        };
        let mut snapshot = Snapshot::from_wait(
            header,
            crate::ssh::health::LogFollowSnapshot {
                first: 201,
                lines: vec!["context".into(), "".into(), "matched 雪".into()].into(),
                shortened: true,
            },
        );
        let mut bytes = Vec::new();
        snapshot.write(&mut bytes)?;
        let mut input = bytes.as_slice();
        let saved = Header::read(&mut input)?;
        assert_eq!(saved.scope, Scope::Retained);
        assert_eq!(saved.dropped, 201);
        assert!(saved.shortened);
        assert_eq!(input, "context\n\nmatched 雪\n".as_bytes());
        Ok(())
    }

    #[test]
    fn recent_journal_retention_metadata_round_trips_outside_the_saved_body() -> Result<()> {
        let body = "2026-07-10T12:00:00Z first retained\n2026-07-10T12:00:01Z newest retained\n";
        let mut snapshot = Snapshot {
            header: Header {
                endpoint: "dev@example:22".into(),
                source: "Systemd journal for worker.service".into(),
                container_id: None,
                severity: JournalSeverity::Warning,
                boot: None,
                watch_round: None,
                docker_sample: None,
                scope: Scope::Recent,
                clock: Clock::Original,
                dropped: 42,
                shortened: true,
                body_offset: 0,
            },
            body: Body::Text(body.into()),
        };
        let mut output = Vec::new();
        snapshot.write(&mut output)?;
        let output = String::from_utf8(output)?;
        assert!(output.contains("42 earlier journal lines omitted\n"));
        assert!(output.contains("Incomplete or oversized final journal lines omitted\n\n"));
        let mut input = output.as_bytes();
        let saved = Header::read(&mut input)?;
        assert_eq!(saved.scope, Scope::Recent);
        assert_eq!(saved.dropped, 42);
        assert!(saved.shortened);
        assert_eq!(
            saved.shortened_label(),
            "Incomplete or oversized final journal lines omitted"
        );
        assert_eq!(input, body.as_bytes());
        assert_eq!(&output.as_bytes()[saved.body_offset as usize..], input);

        let legacy = output
            .replace(
                "earlier journal lines omitted",
                "earlier live lines dropped",
            )
            .replace(
                "Incomplete or oversized final journal lines omitted",
                "Some live lines were shortened",
            );
        let legacy_header = Header::read(&mut legacy.as_bytes())?;
        assert_eq!(legacy_header.dropped, 42);
        assert!(legacy_header.shortened);
        Ok(())
    }

    #[test]
    fn recent_docker_retention_keeps_the_container_identity_and_plain_log_body() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let body = "2026-07-10T12:00:00Z first retained\n2026-07-10T12:00:01Z newest retained\n";
        let mut snapshot = Snapshot {
            header: Header {
                endpoint: "dev@example:22".into(),
                source: format!("{DOCKER_LOGS_SOURCE_PREFIX}{}", id.full()),
                container_id: Some(id.full().into()),
                severity: JournalSeverity::All,
                boot: None,
                watch_round: None,
                docker_sample: None,
                scope: Scope::Recent,
                clock: Clock::Original,
                dropped: 23,
                shortened: true,
                body_offset: 0,
            },
            body: Body::Text(body.into()),
        };
        let mut output = Vec::new();
        snapshot.write(&mut output)?;
        let output = String::from_utf8(output)?;
        assert!(output.contains("23 earlier Docker log lines omitted\n"));
        assert!(output.contains("Incomplete or oversized final Docker log lines omitted\n\n"));
        let mut input = output.as_bytes();
        let saved = Header::read(&mut input)?;
        assert_eq!(saved.scope, Scope::Recent);
        assert_eq!(saved.container_id.as_deref(), Some(id.full()));
        assert_eq!(saved.dropped, 23);
        assert!(saved.shortened);
        assert_eq!(&output.as_bytes()[saved.body_offset as usize..], input);
        assert_eq!(input, body.as_bytes());

        let legacy = output
            .replace(
                "earlier Docker log lines omitted",
                "earlier live lines dropped",
            )
            .replace(saved.shortened_label(), "Some live lines were shortened");
        let legacy_header = Header::read(&mut legacy.as_bytes())?;
        assert_eq!(legacy_header.dropped, 23);
        assert!(legacy_header.shortened);
        Ok(())
    }

    #[test]
    fn container_event_snapshot_preserves_identity_time_and_event_details() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let start = DateTime::parse_from_rfc3339("2026-07-10T12:00:01.123456789Z")?.to_utc();
        let later = DateTime::parse_from_rfc3339("2026-07-10T12:00:02Z")?.to_utc();
        let range = LogRange::around_sample(start).unwrap();
        let event = |time, action: &str, exit_code, signal: Option<&str>| ContainerEvent {
            time: Some(time),
            action: action.into(),
            exit_code,
            signal: signal.map(str::to_owned),
        };
        let events = vec![
            event(later, "kill", None, Some("15\r\nforged entry")),
            event(start, "die", Some(137), None),
            event(start, "start", None, None),
        ];
        let mut snapshot =
            Snapshot::from_container_events("dev@example:22".into(), &id, range, events)?;
        let mut bytes = Vec::new();
        snapshot.write(&mut bytes)?;
        let mut input = bytes.as_slice();
        let header = Header::read(&mut input)?;
        assert!(header.is_docker_events());
        assert_eq!(header.endpoint, "dev@example:22");
        assert_eq!(header.source, format!("Docker events for {}", id.full()));
        assert_eq!(header.container_id.as_deref(), Some(id.full()));
        assert_eq!(header.scope, Scope::Range(range));
        assert_eq!(header.clock, Clock::Windows);
        let rows: Vec<_> = std::str::from_utf8(input)?.lines().collect();
        assert_eq!(
            rows.iter()
                .map(|line| without_timestamp(line))
                .collect::<Vec<_>>(),
            [
                "start",
                "die · Exit 137",
                "kill · Signal 15\\r\\nforged entry"
            ]
        );
        for (row, time) in rows.into_iter().zip([start, start, later]) {
            let display_time = leading_timestamp(row.as_bytes()).unwrap();
            assert_eq!(display_time.to_utc(), time);
            assert_eq!(display_time.offset(), time.with_timezone(&Local).offset());
        }
        Ok(())
    }

    #[test]
    fn validates_and_normalizes_old_and_new_control_service_requests() -> Result<()> {
        let old_request = json!({
            "source": {"kind": "service", "unit": "worker@demo.service"}
        });
        let old: Options = serde_json::from_value(old_request.clone())?;
        assert!(matches!(
            old.source.destination()?,
            Destination::Service(unit, filter)
                if unit.name() == "worker@demo.service" && filter == JournalFilter::default()
        ));
        assert_eq!(serde_json::to_value(old)?, old_request);

        let compact = "9bad41f738254cc5b7e928eba53a1615";
        for boot in [compact, "9BAD41F7-3825-4CC5-B7E9-28EBA53A1615"] {
            let options: Options = serde_json::from_value(json!({
                "source": {"kind": "service", "unit": "worker@demo.service", "boot": boot, "severity": "warning"}
            }))?;
            assert!(matches!(
                options.source.destination()?,
                Destination::Service(unit, JournalFilter {
                    severity: JournalSeverity::Warning, boot: Some(id),
                }) if unit.name() == "worker@demo.service" && id.as_str() == compact
            ));
        }
        for boot in [
            "0",
            "00000000-0000-0000-0000-000000000000",
            "9bad41f7_3825-4cc5-b7e9-28eba53a1615",
        ] {
            let options: Options = serde_json::from_value(json!({
                "source": {"kind": "service", "unit": "worker@demo.service", "boot": boot}
            }))?;
            assert!(options.validate().is_err());
        }
        assert!(
            serde_json::from_value::<Options>(json!({
                "source": {"kind": "container", "id": "a".repeat(64), "boot": compact}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<Options>(json!({
                "source": {"kind": "container", "id": "a".repeat(64), "severity": "warning"}
            }))
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn timer_snapshots_validate_a_concrete_unit_and_normalize_boot_ids() -> Result<()> {
        let unit = r"cache@north\x2dwest.timer";
        let options: Options = serde_json::from_value(json!({
            "source": {
                "kind": "timer",
                "unit": unit,
                "severity": "warning",
                "boot": "9BAD41F7-3825-4CC5-B7E9-28EBA53A1615",
            }
        }))?;
        assert!(matches!(
            options.source.destination()?,
            Destination::Timer(timer, JournalFilter {
                severity: JournalSeverity::Warning, boot: Some(boot),
            }) if timer.name() == unit && boot.as_str() == "9bad41f738254cc5b7e928eba53a1615"
        ));
        for invalid in ["*.timer", "cache@.timer", "cache.service"] {
            let options: Options = serde_json::from_value(json!({
                "source": {"kind": "timer", "unit": invalid}
            }))?;
            assert!(options.validate().is_err(), "{invalid}");
        }
        assert!(
            serde_json::from_value::<Options>(json!({
                "source": {
                    "kind": "timer", "unit": unit, "invocation": "abcdef0123456789abcdef0123456789"
                }
            }))
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn invocation_capture_requires_an_exact_id_and_preserves_its_filters() -> Result<()> {
        let options: Options = serde_json::from_value(json!({
            "source": {
                "kind": "service",
                "unit": "worker@demo.service",
                "invocation": "ABCDEF0123456789ABCDEF0123456789",
                "severity": "error",
                "boot": "9bad41f7-3825-4cc5-b7e9-28eba53a1615",
            }
        }))?;
        assert!(matches!(
            options.source.destination()?,
            Destination::Invocation(unit, id, JournalFilter {
                severity: JournalSeverity::Error,
                boot: Some(boot),
            }) if unit.name() == "worker@demo.service"
                && id.as_str() == "abcdef0123456789abcdef0123456789"
                && boot.as_str() == "9bad41f738254cc5b7e928eba53a1615"
        ));
        for invalid in ["", "-1", "00000000000000000000000000000000"] {
            let options: Options = serde_json::from_value(json!({
                "source": {"kind": "service", "unit": "worker.service", "invocation": invalid}
            }))?;
            assert!(options.validate().is_err(), "{invalid:?}");
        }
        assert!(
            serde_json::from_value::<Options>(json!({
                "source": {"kind": "journal", "invocation": "abcdef0123456789abcdef0123456789"}
            }))
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn includes_both_command_boundary_seconds_across_the_repeated_hour() -> Result<()> {
        let started = DateTime::parse_from_rfc3339("2026-11-01T01:59:59.875-07:00")?;
        let finished = DateTime::parse_from_rfc3339("2026-11-01T01:00:00-08:00")?;
        let bounds = Bounds::cover_command(CommandTiming {
            started_unix_ms: Some(started.timestamp_millis().try_into()?),
            finished_unix_ms: finished.timestamp_millis().try_into()?,
            duration_ms: Some(125),
        })?;
        assert_eq!(bounds.from, started.timestamp());
        assert_eq!(bounds.before, finished.timestamp() + 1);
        Ok(())
    }

    #[test]
    fn permits_instant_commands_and_rejects_unknown_or_reversed_times() -> Result<()> {
        let timing = CommandTiming {
            started_unix_ms: Some(2500),
            finished_unix_ms: 2500,
            duration_ms: Some(0),
        };
        let bounds = Bounds::cover_command(timing)?;
        assert_eq!((bounds.from, bounds.before), (2, 3));
        assert!(
            Bounds::cover_command(CommandTiming {
                started_unix_ms: None,
                ..timing
            })
            .is_err()
        );
        assert!(
            Bounds::cover_command(CommandTiming {
                finished_unix_ms: 2499,
                ..timing
            })
            .is_err()
        );
        Ok(())
    }
}
