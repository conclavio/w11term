use super::{
    super::{CONTAINER_USAGE_LIMIT, ContainerId, ContainerUsage},
    read_bounded,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{self, Write},
    path::Path,
};

mod archive;
mod check;
mod comparison;
mod recording;
pub(super) use archive::ARCHIVE_KIND;
pub use archive::{Archive, ArchiveView};
pub use check::{Budget, CheckReport};
pub use comparison::{Change, Selection, format_points};
pub(super) use recording::{
    ARCHIVE_KIND as RECORDING_ARCHIVE_KIND, KIND as RECORDING_KIND,
    MAX_ARCHIVE_BYTES as MAX_RECORDING_ARCHIVE_BYTES, MAX_RECORDING_BYTES,
};
pub use recording::{
    ContainerSummary as RecordingContainer, DockerPeakEvidencePlan, DockerPeakEvidenceSample,
    GapReason, MetricSummary as RecordingMetric, Peak as RecordingPeak, PeakCheckReport,
    PeakRegressionReason, PeakRegressionReport, Recording, RecordingArchive, RecordingArchiveGate,
    RecordingArchiveView, RecordingChangeDirection, RecordingComparison,
    RecordingComparisonOptions, RecordingComparisonRow, RecordingMatchKind,
    Sample as RecordingSample, Slot as RecordingSlot, validate_recording_budgets,
};

pub(super) const KIND: &str = "w11term-docker-usage";
const SCHEMA_VERSION: u8 = 1;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Report {
    kind: String,
    schema_version: u8,
    pub endpoint: Endpoint,
    sampled_at: String,
    pub stale: bool,
    pub scope: Scope,
    pub sort: Sort,
    pub reported_containers: usize,
    pub containers: Vec<Row>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub user: String,
    pub port: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub filter: String,
}

impl Scope {
    pub fn label(&self) -> String {
        match (&self.compose_project, &self.compose_service) {
            (Some(project), Some(service)) => format!("Compose · {project} / {service}"),
            (Some(project), None) => format!("Compose · {project}"),
            _ => "Docker container list".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Cpu,
    #[serde(rename = "memory_used")]
    Memory,
    MemoryLimit,
}

impl Sort {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Cpu, "CPU usage"),
        (Self::Memory, "Memory used"),
        (Self::MemoryLimit, "Memory limit usage"),
    ];

    fn absolute_unit(self) -> &'static str {
        match self {
            Self::Memory => "bytes",
            Self::Cpu | Self::MemoryLimit => "hundredths-of-a-percent",
        }
    }

    fn increase_unit(self) -> &'static str {
        match self {
            Self::Memory => "bytes",
            Self::Cpu | Self::MemoryLimit => "hundredths-of-a-percentage-point",
        }
    }

    pub fn comparison_label(self) -> &'static str {
        match self {
            Self::Cpu => "Largest CPU change",
            Self::Memory => "Largest memory change",
            Self::MemoryLimit => "Largest memory limit change",
        }
    }

    pub fn live_value(self, reading: &ContainerUsage) -> Option<u64> {
        match self {
            Self::Cpu => reading.cpu_basis_points(),
            Self::Memory => reading.memory_used_bytes(),
            Self::MemoryLimit => reading.memory_basis_points(),
        }
    }

    pub fn saved_value(self, reading: &Reading) -> Option<u64> {
        match self {
            Self::Cpu => reading.cpu_basis_points,
            Self::Memory => reading.memory_used_bytes,
            Self::MemoryLimit => reading.memory_limit_basis_points,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub usage: Option<Reading>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Reading {
    pub cpu_basis_points: Option<u64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_limit_basis_points: Option<u64>,
    pub memory_display: String,
    pub network_display: String,
    pub block_io_display: String,
    pub tasks: Option<u64>,
}

impl From<&ContainerUsage> for Reading {
    fn from(reading: &ContainerUsage) -> Self {
        Self {
            cpu_basis_points: reading.cpu_basis_points(),
            memory_used_bytes: reading.memory_used_bytes(),
            memory_limit_basis_points: reading.memory_basis_points(),
            memory_display: reading.memory_display().into_owned(),
            network_display: reading.network_display().into_owned(),
            block_io_display: reading.block_io_display().into_owned(),
            tasks: reading.tasks(),
        }
    }
}

pub fn format_percent(basis_points: u64) -> String {
    format!("{}.{:02}%", basis_points / 100, basis_points % 100)
}

pub fn usage_display(text: &str) -> &str {
    if matches!(text.trim(), "" | "--" | "-- / --") {
        "Unavailable"
    } else {
        text
    }
}

pub fn format_memory_usage(display: &str, limit_usage: Option<u64>) -> String {
    let display = usage_display(display);
    match limit_usage {
        Some(limit_usage) => format!("{display} ({})", format_percent(limit_usage)),
        None => display.into(),
    }
}

impl Report {
    pub fn new(
        endpoint: Endpoint,
        sampled_at: DateTime<FixedOffset>,
        stale: bool,
        scope: Scope,
        sort: Sort,
        containers: Vec<Row>,
    ) -> Self {
        let reported_containers = containers.iter().filter(|row| row.usage.is_some()).count();
        Self {
            kind: KIND.into(),
            schema_version: SCHEMA_VERSION,
            endpoint,
            sampled_at: sampled_at.to_rfc3339_opts(SecondsFormat::Millis, false),
            stale,
            scope,
            sort,
            reported_containers,
            containers,
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, MAX_BYTES, "Docker usage snapshot exceeds 1 MiB")?;
        Self::parse(&bytes)
    }

    pub fn sampled_at(&self) -> Result<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(&self.sampled_at).context("Invalid Docker usage sample time")
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let report: Self =
            serde_json::from_slice(bytes).context("Invalid Docker usage snapshot JSON")?;
        report.validate()?;
        Ok(report)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.kind == KIND, "Choose a Docker usage snapshot");
        ensure!(
            self.schema_version == SCHEMA_VERSION,
            "Unsupported Docker usage snapshot version {}",
            self.schema_version
        );
        self.sampled_at()?;
        validate_identity(&self.endpoint, &self.scope)?;
        validate_rows(&self.containers)?;
        ensure!(
            self.reported_containers
                == self
                    .containers
                    .iter()
                    .filter(|row| row.usage.is_some())
                    .count(),
            "Docker usage snapshot coverage does not match its readings"
        );
        Ok(())
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        if bytes.len() as u64 >= MAX_BYTES {
            return Err(io::Error::other("Docker usage snapshot exceeds 1 MiB"));
        }
        output.write_all(&bytes)?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

fn validate_identity(endpoint: &Endpoint, scope: &Scope) -> Result<()> {
    ensure!(
        !endpoint.host.trim().is_empty() && !endpoint.user.trim().is_empty() && endpoint.port != 0,
        "Invalid Docker usage SSH endpoint"
    );
    ensure!(
        scope.compose_service.is_none() || scope.compose_project.is_some(),
        "Docker usage service has no Compose project"
    );
    Ok(())
}

fn validate_rows(rows: &[Row]) -> Result<()> {
    ensure!(
        (1..=CONTAINER_USAGE_LIMIT).contains(&rows.len()),
        "Invalid container count in Docker usage snapshot"
    );
    let mut seen = HashSet::new();
    for row in rows {
        let id = ContainerId::parse(row.id.clone())?;
        ensure!(
            seen.insert(id),
            "Duplicate container ID in Docker usage snapshot"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_exported_schema_and_rejects_invalid_identity_coverage_and_versions() -> Result<()>
    {
        let id = "a".repeat(64);
        let mut report = json!({
            "kind": KIND, "schema_version": 1,
            "endpoint": {"host": "docker.example", "user": "test", "port": 2222},
            "sampled_at": "2026-01-01T00:05:00.000-08:00", "stale": true,
            "scope": {"compose_project": "edge", "compose_service": null, "filter": "web"},
            "sort": "memory_used", "reported_containers": 0,
            "containers": [{"id": id, "name": "web", "usage": null}]
        });
        let parsed = Report::parse(report.to_string().as_bytes())?;
        let mut written = Vec::new();
        parsed.write(&mut written)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&written)?,
            report
        );
        assert_eq!(parsed.sampled_at()?.offset().local_minus_utc(), -28_800);

        report["schema_version"] = json!(2);
        assert!(
            Report::parse(report.to_string().as_bytes())
                .err()
                .unwrap()
                .to_string()
                .contains("version")
        );
        report["schema_version"] = json!(1);
        report["reported_containers"] = json!(1);
        assert!(Report::parse(report.to_string().as_bytes()).is_err());
        report["reported_containers"] = json!(0);
        let duplicate = report["containers"][0].clone();
        report["containers"].as_array_mut().unwrap().push(duplicate);
        assert!(Report::parse(report.to_string().as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn serializes_partial_readings_without_inventing_zero_memory() -> Result<()> {
        let id = "a".repeat(64);
        let reading = serde_json::from_value(json!({
            "ID": id, "CPUPerc": "0.00%", "MemUsage": "0B / 0B", "MemPerc": "0.00%",
            "NetIO": "--", "BlockIO": null, "PIDs": "3"
        }))?;
        let report = Report::new(
            Endpoint {
                host: "docker.example".into(),
                user: "test".into(),
                port: 22,
            },
            DateTime::from_timestamp(0, 0).unwrap().fixed_offset(),
            false,
            Scope::default(),
            Sort::Cpu,
            vec![Row {
                id,
                name: "worker".into(),
                usage: Some(Reading::from(&reading)),
            }],
        );
        let mut written = Vec::new();
        report.write(&mut written)?;
        let encoded: serde_json::Value = serde_json::from_slice(&written)?;
        assert_eq!(encoded["schema_version"], 1);
        assert_eq!(encoded["reported_containers"], 1);
        let usage = &encoded["containers"][0]["usage"];
        assert_eq!(usage["cpu_basis_points"], 0);
        assert!(usage["memory_used_bytes"].is_null());
        assert!(usage["memory_limit_basis_points"].is_null());
        assert_eq!(usage["memory_display"], "Unavailable");
        assert_eq!(usage["network_display"], "Unavailable");
        assert_eq!(usage["block_io_display"], "Unavailable");
        assert_eq!(usage["tasks"], 3);
        let read = Report::parse(&written)?;
        let reading = read.containers[0].usage.as_ref().unwrap();
        assert_eq!(Sort::Cpu.saved_value(reading), Some(0));
        assert_eq!(Sort::Memory.saved_value(reading), None);
        assert_eq!(Sort::MemoryLimit.saved_value(reading), None);
        Ok(())
    }

    #[test]
    fn refuses_to_write_a_snapshot_the_reader_would_reject_for_size() {
        let report = Report::new(
            Endpoint {
                host: "docker.example".into(),
                user: "test".into(),
                port: 22,
            },
            DateTime::from_timestamp(0, 0).unwrap().fixed_offset(),
            false,
            Scope {
                compose_project: None,
                compose_service: None,
                filter: "a".repeat(MAX_BYTES as usize),
            },
            Sort::Cpu,
            vec![Row {
                id: "a".repeat(64),
                name: "worker".into(),
                usage: None,
            }],
        );
        let mut written = Vec::new();
        assert!(report.write(&mut written).is_err());
        assert!(written.is_empty());
    }
}
