use super::{super::saved::read_bounded, Reading};
use crate::{
    diagnostic_text::{bytes, safe_text},
    ssh::Endpoint,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};

pub(in crate::ssh::health) const KIND: &str = "w11term-ssh-group-health";
const VERSION: u32 = 1;
pub(in crate::ssh::health) const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Roster,
    Cpu,
    Memory,
    Load,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    kind: String,
    schema_version: u32,
    pub(super) group: String,
    started_at: String,
    pub(super) completed_at: String,
    sort: Sort,
    pub(super) hosts: Vec<Host>,
}

#[derive(Serialize, Deserialize)]
pub struct Host {
    pane_id: u64,
    pub(super) name: String,
    profile: Option<String>,
    pub(super) endpoint: String,
    status: Status,
    pub(super) reading: Option<Sample>,
    pub(super) error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Sampled,
    Error,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Sample {
    sampled_at: String,
    pub(super) cpu_percent: Option<u8>,
    pub(super) memory_used_bytes: u64,
    memory_total_bytes: u64,
    pub(super) load_one_minute: f64,
}

impl Report {
    pub fn new(
        group: &str,
        started_at: DateTime<FixedOffset>,
        completed_at: DateTime<FixedOffset>,
        sort: Sort,
        hosts: Vec<Host>,
    ) -> Self {
        Self {
            kind: KIND.into(),
            schema_version: VERSION,
            group: group.into(),
            started_at: stamp(started_at),
            completed_at: stamp(completed_at),
            sort,
            hosts,
        }
    }

    pub fn write(&self, file: impl Write) -> io::Result<()> {
        let mut file = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.flush()
    }

    pub fn group_name(&self) -> &str {
        &self.group
    }

    pub fn caption(&self) -> String {
        format!(
            "{} · {}",
            safe_text(&self.group),
            local_time(&self.completed_at)
        )
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&read_bounded(
            path,
            MAX_BYTES,
            "SSH group Health report exceeds 8 MiB",
        )?)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let report: Self =
            serde_json::from_slice(bytes).context("Invalid SSH group Health report")?;
        report.validate()
    }

    pub fn from_document(document: serde_json::Value) -> Result<Self> {
        let report: Self =
            serde_json::from_value(document).context("Invalid SSH group Health report")?;
        report.validate()
    }

    fn validate(self) -> Result<Self> {
        ensure!(
            self.kind == KIND && self.schema_version == VERSION && !self.hosts.is_empty(),
            "Expected a version 1 SSH group Health report with at least one host"
        );
        DateTime::parse_from_rfc3339(&self.started_at).context("Invalid check start time")?;
        DateTime::parse_from_rfc3339(&self.completed_at)
            .context("Invalid check completion time")?;
        for host in &self.hosts {
            host.validate()
                .with_context(|| format!("Invalid host {}", host.endpoint))?;
        }
        Ok(self)
    }
}

impl Host {
    pub fn new(
        pane_id: u64,
        name: &str,
        profile: Option<&str>,
        endpoint: &str,
        result: Result<&Reading, &str>,
    ) -> Self {
        let (status, reading, error) = match result {
            Ok(reading) => (
                Status::Sampled,
                Some(Sample {
                    sampled_at: stamp(reading.sampled_at),
                    cpu_percent: reading.cpu_percent,
                    memory_used_bytes: reading.memory_used,
                    memory_total_bytes: reading.memory_total,
                    load_one_minute: reading.load_one_minute,
                }),
                None,
            ),
            Err(error) => (Status::Error, None, Some(error.into())),
        };
        Self {
            pane_id,
            name: name.into(),
            profile: profile.map(str::to_owned),
            endpoint: endpoint.into(),
            status,
            reading,
            error,
        }
    }

    pub(super) fn key(&self) -> Option<Endpoint> {
        Endpoint::from_display(&self.endpoint)
    }

    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn detail(&self) -> String {
        if let Some(sample) = &self.reading {
            let cpu = sample
                .cpu_percent
                .map_or_else(|| "Unavailable".into(), |n| format!("{n}%"));
            format!(
                "CPU {cpu} · RAM {} / {} · 1 min load {:.2} · {}",
                bytes(sample.memory_used_bytes),
                bytes(sample.memory_total_bytes),
                sample.load_one_minute,
                local_time(&sample.sampled_at)
            )
        } else {
            safe_text(self.error.as_deref().unwrap_or("Reading unavailable"))
        }
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.key().is_some(),
            "Expected an SSH username, host, and port"
        );
        match (&self.status, &self.reading, &self.error) {
            (Status::Sampled, Some(reading), None) => {
                DateTime::parse_from_rfc3339(&reading.sampled_at).context("Invalid sample time")?;
                ensure!(
                    reading.cpu_percent.is_none_or(|cpu| cpu <= 100)
                        && reading.memory_used_bytes <= reading.memory_total_bytes
                        && reading.load_one_minute.is_finite()
                        && reading.load_one_minute >= 0.0,
                    "Invalid CPU, memory, or load measurement"
                );
            }
            (Status::Error, None, Some(error)) if !error.is_empty() => {}
            _ => anyhow::bail!("Expected a single reading or error"),
        }
        Ok(())
    }
}

pub(super) fn stamp(timestamp: DateTime<FixedOffset>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, false)
}

pub(super) fn local_time(timestamp: &str) -> String {
    DateTime::parse_from_rfc3339(timestamp).map_or_else(
        |_| safe_text(timestamp),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        },
    )
}
