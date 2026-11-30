//! Snapshots collected on the authenticated pane's sibling SSH channel.
use super::{
    Clock, Header, MAGIC, SYSTEM_JOURNAL_SOURCE, Scope,
    text::{TimestampFormat, write_log},
};
use crate::{
    diagnostic_text::{safe_text, ssh_endpoint},
    ssh::health::{
        ContainerId, Journal, JournalBootId, JournalFilter, JournalSeverity, LogRange, ServiceUnit,
        Target, parse_log_time,
    },
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufReader, Seek, Write},
};
use tokio::sync::oneshot;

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
    Service {
        unit: String,
    },
    Container {
        id: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    from: i64,
    before: i64,
}

impl Bounds {
    pub fn parse(from: &str, before: &str) -> Result<Self> {
        let from = parse_log_time(from, &Local).context("Invalid --from")?;
        let before = parse_log_time(before, &Local).context("Invalid --before")?;
        let range = LogRange::new(from, before)?;
        let (from, before) = range.bounds();
        Ok(Self {
            from: from.timestamp(),
            before: before.timestamp(),
        })
    }

    fn range(self) -> Result<LogRange> {
        LogRange::new(
            DateTime::from_timestamp(self.from, 0).context("Invalid SSH log start time")?,
            DateTime::from_timestamp(self.before, 0).context("Invalid SSH log end time")?,
        )
    }
}

enum Destination {
    Journal(JournalFilter),
    Service(ServiceUnit),
    Container(ContainerId),
}

impl Source {
    fn destination(&self) -> Result<Destination> {
        Ok(match self {
            Self::Journal { severity, boot } => Destination::Journal(JournalFilter {
                severity: *severity,
                boot: boot.as_deref().map(JournalBootId::parse).transpose()?,
            }),
            Self::Service { unit } => {
                let unit = ServiceUnit::parse(unit)?;
                ensure!(
                    unit.has_journal(),
                    "Select a specific systemd service instance"
                );
                Destination::Service(unit)
            }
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
    Recent(String),
    Range(File),
}

impl Snapshot {
    pub(crate) fn collect(
        target: Target,
        options: Options,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Self> {
        let destination = options.source.destination()?;
        let range = options.range.map(Bounds::range).transpose()?;
        let (host, user, port, _) = target.link.verified_endpoint();
        let endpoint = safe_text(&ssh_endpoint(user, host, port));
        let (source, container_id, filter) = match &destination {
            Destination::Journal(filter) => (SYSTEM_JOURNAL_SOURCE.into(), None, filter.clone()),
            Destination::Service(unit) => (
                format!("Systemd journal for {}", safe_text(unit.name())),
                None,
                JournalFilter::default(),
            ),
            Destination::Container(id) => (
                format!("Docker logs for {}", id.full()),
                Some(id.full().into()),
                JournalFilter::default(),
            ),
        };
        let body = if let Some(range) = range {
            Body::Range(match destination {
                Destination::Journal(filter) => {
                    target.journal_range_blocking(Journal::System(&filter), range, &mut cancel)?
                }
                Destination::Service(unit) => {
                    target.service_log_range_blocking(unit, range, &mut cancel)?
                }
                Destination::Container(id) => {
                    target.container_log_range_blocking(id, range, &mut cancel)?
                }
            })
        } else {
            Body::Recent(match destination {
                Destination::Journal(filter) => {
                    target.journal_blocking(Journal::System(&filter), cancel)?
                }
                Destination::Service(unit) => target.service_journal_blocking(unit, cancel)?,
                Destination::Container(id) => target.container_logs_blocking(id, cancel)?,
            })
        };
        Ok(Self {
            header: Header {
                endpoint,
                source,
                container_id,
                severity: filter.severity,
                boot: filter.boot,
                scope: range.map_or(Scope::Recent, Scope::Range),
                clock: if options.original_timestamps {
                    Clock::Original
                } else {
                    Clock::Windows
                },
                dropped: 0,
                shortened: false,
                body_offset: 0,
            },
            body,
        })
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
            Body::Recent(text) => write_log(text.as_bytes(), &mut output, timestamps)?,
            Body::Range(file) => {
                file.rewind()?;
                write_log(BufReader::new(file), &mut output, timestamps)?;
            }
        }
        output.flush()
    }
}
