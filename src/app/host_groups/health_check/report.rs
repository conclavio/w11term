use super::{Order, Row};
use crate::app::host_groups::address::Endpoint;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::Path,
};

const KIND: &str = "w11term-ssh-group-health";
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Report {
    kind: String,
    schema_version: u32,
    pub(super) group: String,
    started_at: String,
    pub(super) completed_at: String,
    sort: Order,
    pub(super) hosts: Vec<Host>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Host {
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
    pub(super) fn new(
        group: &str,
        started_at: DateTime<FixedOffset>,
        completed_at: DateTime<FixedOffset>,
        sort: Order,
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

    pub(super) fn write(&self, file: impl Write) -> io::Result<()> {
        let mut file = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.flush()
    }

    pub(super) fn load(path: &Path) -> Result<Self> {
        let file = File::open(path).context("Could not open the baseline report")?;
        ensure!(
            file.metadata()?.is_file(),
            "The baseline must be a regular file"
        );
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "SSH group Health report exceeds 8 MiB"
        );
        Self::parse(&bytes)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let report: Self =
            serde_json::from_slice(bytes).context("Invalid SSH group Health report")?;
        ensure!(
            report.kind == KIND && report.schema_version == VERSION && !report.hosts.is_empty(),
            "Expected a version 1 SSH group Health report with at least one host"
        );
        DateTime::parse_from_rfc3339(&report.started_at).context("Invalid check start time")?;
        DateTime::parse_from_rfc3339(&report.completed_at)
            .context("Invalid check completion time")?;
        for host in &report.hosts {
            host.validate()
                .with_context(|| format!("Invalid host {}", host.endpoint))?;
        }
        Ok(report)
    }
}

impl Host {
    pub(super) fn capture(row: &Row) -> Option<Self> {
        let (status, reading, error) = match row.reading.as_ref()? {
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
            Err(error) => (Status::Error, None, Some(error.clone())),
        };
        Some(Self {
            pane_id: row.pane,
            name: row.names.label.clone(),
            profile: row.profile.clone(),
            endpoint: row.names.address().into(),
            status,
            reading,
            error,
        })
    }

    pub(super) fn key(&self) -> Option<Endpoint> {
        Endpoint::from_display(&self.endpoint)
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

fn stamp(timestamp: DateTime<FixedOffset>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, false)
}
