use super::{ProcessMemory, parse};
use crate::ssh::health::saved::read_bounded;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{io::Write, num::NonZeroU32, path::Path, sync::Arc};

pub const KIND: &str = "w11term-ssh-process-memory";
pub(crate) const MAX_BYTES: u64 = 128 * 1024;
const VERSION: u32 = 1;
const MAX_ENDPOINT_FIELD: usize = 1024;
const TOO_LARGE: &str = "SSH process memory report exceeds 128 KiB";

#[derive(Clone, Deserialize, Serialize)]
struct Endpoint {
    host: String,
    user: String,
    port: u16,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Process {
    pid: NonZeroU32,
    start_time_ticks: u64,
}

#[derive(Deserialize, Serialize)]
pub(super) struct FileReport<T> {
    kind: T,
    schema_version: u32,
    endpoint: Endpoint,
    process: Process,
    sampled_at: T,
    stale: bool,
    reading: T,
}

#[derive(Clone)]
pub struct Report {
    endpoint: Endpoint,
    process: Process,
    pub sampled_at: DateTime<FixedOffset>,
    pub stale: bool,
    pub memory: Arc<ProcessMemory>,
}

impl Report {
    pub fn new(
        (host, user, port): (&str, &str, u16),
        (pid, start_time_ticks): (NonZeroU32, u64),
        sampled_at: DateTime<FixedOffset>,
        stale: bool,
        memory: Arc<ProcessMemory>,
    ) -> Self {
        Self {
            endpoint: Endpoint {
                host: host.into(),
                user: user.into(),
                port,
            },
            process: Process {
                pid,
                start_time_ticks,
            },
            sampled_at,
            stale,
            memory,
        }
    }

    pub fn identity(&self) -> (NonZeroU32, u64) {
        (self.process.pid, self.process.start_time_ticks)
    }

    pub fn endpoint(&self) -> (&str, &str, u16) {
        (&self.endpoint.host, &self.endpoint.user, self.endpoint.port)
    }

    pub fn write(&self, mut out: impl Write) -> Result<()> {
        let timestamp = self
            .sampled_at
            .to_rfc3339_opts(SecondsFormat::Millis, false);
        let file = self.file_report(timestamp.as_str())?;
        let data = serde_json::to_vec_pretty(&file)?;
        ensure!(data.len() as u64 <= MAX_BYTES, "{TOO_LARGE}");
        out.write_all(&data)
            .context("Writing the SSH process memory report")
    }

    pub(super) fn file_report<'a, Text: From<&'a str>>(
        &'a self,
        timestamp: Text,
    ) -> Result<FileReport<Text>> {
        self.endpoint.validate()?;
        Ok(FileReport {
            kind: KIND.into(),
            schema_version: VERSION,
            endpoint: self.endpoint.clone(),
            process: self.process,
            sampled_at: timestamp,
            stale: self.stale,
            reading: self.memory.probe_output.as_ref().into(),
        })
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::parse(&read_bounded(path, MAX_BYTES, TOO_LARGE)?)
    }

    fn parse(data: &[u8]) -> Result<Self> {
        let file: FileReport<String> =
            serde_json::from_slice(data).context("Reading the SSH process memory report")?;
        Self::from_file_report(file)
    }

    pub(super) fn from_file_report(file: FileReport<String>) -> Result<Self> {
        ensure!(
            file.kind == KIND,
            "Choose a saved SSH process memory report"
        );
        ensure!(
            file.schema_version == VERSION,
            "Unsupported SSH process memory report version {}",
            file.schema_version
        );
        file.endpoint.validate()?;
        let sampled_at =
            DateTime::parse_from_rfc3339(&file.sampled_at).context("Invalid memory sample time")?;
        let memory =
            parse(file.reading.as_bytes()).context("Invalid saved process memory reading")?;
        Ok(Self {
            endpoint: file.endpoint,
            process: file.process,
            sampled_at,
            stale: file.stale,
            memory: Arc::new(memory),
        })
    }
}

impl Endpoint {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.port != 0
                && [&self.host, &self.user]
                    .into_iter()
                    .all(|field| !field.is_empty() && field.len() <= MAX_ENDPOINT_FIELD),
            "Invalid SSH endpoint in the process memory report"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::process_memory::{MemoryValue, ParentCoverage};

    #[test]
    fn saves_the_original_reading_and_validates_it_when_opened() -> Result<()> {
        let raw = b"w11term-health-process-memory-v1\nVmRSS\t4096\nRssAnon\t0\n\
                    cgroup.path\tL2dyb3VwL3//\ncgroup.memory.max\tmax\n\
                    cgroup.pressure.some\tavg10=1.25 avg60=0.50 avg300=0.00\n\
                    cgroup.stat.pgfault\t12\ncgroup.parent\t1\n\
                    cgroup.parent.memory.max\t4096\ncgroup.parents\tpartial\nend\n";
        let sampled_at = DateTime::parse_from_rfc3339("2026-11-01T01:30:00.123-07:00")?;
        let report = Report::new(
            ("::1", "ops", 2222),
            (NonZeroU32::new(42).unwrap(), 98765),
            sampled_at,
            true,
            Arc::new(parse(raw)?),
        );
        let mut json = Vec::new();
        report.write(&mut json)?;
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), &json)?;
        assert_eq!(
            crate::ssh::health::saved::artifact_kind(file.path()),
            Some(crate::diagnostic_history::Kind::HealthProcessMemory)
        );
        let restored = Report::open(file.path())?;
        assert_eq!(restored.endpoint(), ("::1", "ops", 2222));
        assert_eq!(restored.identity(), (NonZeroU32::new(42).unwrap(), 98765));
        assert_eq!(restored.sampled_at, sampled_at);
        assert_eq!(restored.sampled_at.offset(), sampled_at.offset());
        assert!(restored.stale);
        assert_eq!(restored.memory.probe_output.as_bytes(), raw);
        assert_eq!(
            restored.memory.resident().last(),
            Some(("Anonymous RSS", 0))
        );
        assert!(restored.memory.rollup().next().is_none());
        let group = restored.memory.cgroup.as_deref().unwrap();
        assert_eq!(group.path, b"/group/\x7f\xff");
        assert_eq!(group.sizes().next().unwrap().1, MemoryValue::Unlimited);
        assert_eq!(group.pressure.some, Some([1.25, 0.5, 0.0]));
        assert_eq!(group.reclaim_counters().next().unwrap().1, 12);
        assert_eq!(group.parent_coverage(), Some(ParentCoverage::Partial));
        assert_eq!(
            group.tightest_parent_hard_limit(),
            Some((&b"/group"[..], 4096))
        );

        let mut invalid: serde_json::Value = serde_json::from_slice(&json)?;
        let original_reading = invalid["reading"].clone();
        invalid["reading"] = "/etc/passwd".into();
        assert!(Report::parse(&serde_json::to_vec(&invalid)?).is_err());
        invalid["reading"] = original_reading;
        invalid["schema_version"] = 2.into();
        assert!(Report::parse(&serde_json::to_vec(&invalid)?).is_err());
        file.as_file().set_len(MAX_BYTES + 1)?;
        assert!(Report::open(file.path()).is_err());
        Ok(())
    }
}
