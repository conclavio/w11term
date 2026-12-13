//! Header of an exported SSH log snapshot.

use super::{
    ContainerId, InvocationId, JournalBootId, JournalSeverity, LogRange, ServiceUnit,
    saved::docker_usage::Sort,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
    num::NonZeroUsize,
    path::Path,
};

pub mod archive;
pub mod bookmarks;
pub mod capture;
pub mod comparison;
pub mod context;
mod docker_verdict;
pub mod file;
pub mod grouping;
pub mod search;
pub mod text;
pub mod time_lookup;
pub mod timeline_report;

pub use docker_verdict::DockerBudgetVerdict;

pub const MAGIC: &str = "w11term SSH log snapshot";
pub const SYSTEM_JOURNAL_SOURCE: &str = super::HostJournal::System.label();
pub const KERNEL_JOURNAL_SOURCE: &str = super::HostJournal::Kernel.label();
pub const SFTP_FILE_SCOPE: &str = "Captured SFTP file";
pub const JOURNAL_SEVERITY_PREFIX: &str = "Journal severity · ";
pub const JOURNAL_BOOT_PREFIX: &str = "Journal boot · ";
const WATCH_ROUND_PREFIX: &str = "Watch round metadata · ";
const MAX_WATCH_NAME_BYTES: usize = 1024;
const DOCKER_SAMPLE_PREFIX: &str = "Docker sample metadata · ";
const MAX_RECORDING_NAME_BYTES: usize = 1024;
const MAX_DOCKER_SAMPLE_BYTES: usize = 4096;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const SFTP_SOURCE_PREFIX: &str = "SFTP log ";
const DOCKER_LOGS_SOURCE_PREFIX: &str = "Docker logs for ";
const COMPOSE_LOGS_SOURCE_PREFIX: &str = "Docker Compose logs for ";
const DOCKER_EVENTS_SOURCE_PREFIX: &str = "Docker events for ";
const DROPPED_LIVE_LINES: &str = " earlier live lines dropped";
const SHORTENED_LIVE_LINES: &str = "Some live lines were shortened";
const OMITTED_JOURNAL_LINES: &str = " earlier journal lines omitted";
const OMITTED_JOURNAL_TAIL: &str = "Incomplete or oversized final journal lines omitted";
const OMITTED_DOCKER_LINES: &str = " earlier Docker log lines omitted";
const OMITTED_DOCKER_TAIL: &str = "Incomplete or oversized final Docker log lines omitted";
const OMITTED_COMPOSE_OUTPUT: &str = "Some Docker Compose log output was omitted";
const COMPOSE_OFFSET_ERROR: &str =
    "Merged Docker Compose snapshots cannot have a global line offset";
// Display escapes can expand otherwise single-byte control characters sixfold.
pub const MAX_BYTES: u64 = super::LOG_RANGE_MAX_BYTES as u64 * 6 + MAX_HEADER_BYTES as u64 + 1;

pub fn invocation_source(unit: &ServiceUnit, id: &InvocationId) -> String {
    format!(
        "Systemd journal for {} · Invocation {}",
        unit.name(),
        id.as_str()
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clock {
    Windows,
    Original,
}

impl Clock {
    pub fn label(self) -> &'static str {
        match self {
            Self::Windows => "Log timestamps in Windows local time",
            Self::Original => "Original log timestamps",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Range(LogRange),
    Recent,
    Retained,
    SftpFile,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub endpoint: String,
    pub source: String,
    pub container_id: Option<String>,
    pub severity: JournalSeverity,
    pub boot: Option<JournalBootId>,
    pub watch_round: Option<WatchRound>,
    pub docker_sample: Option<DockerSampleContext>,
    pub scope: Scope,
    pub clock: Clock,
    pub dropped: usize,
    pub shortened: bool,
    pub body_offset: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerSampleKind {
    Trend,
    ObservedPeak,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DockerSampleContext {
    pub recording_name: String,
    pub kind: DockerSampleKind,
    pub offset_seconds: u64,
    #[serde(
        serialize_with = "write_sample_time",
        deserialize_with = "read_sample_time"
    )]
    pub sampled_at: DateTime<Utc>,
    pub metric: Sort,
    /// Bytes for memory used, hundredths of a percent for CPU and memory limit usage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recorded_verdict: Option<docker_verdict::SampleVerdict>,
}

fn write_sample_time<S: Serializer>(
    time: &DateTime<Utc>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&time.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

fn read_sample_time<'de, D: Deserializer<'de>>(deserializer: D) -> Result<DateTime<Utc>, D::Error> {
    let time = String::deserialize(deserializer)?;
    DateTime::parse_from_rfc3339(&time)
        .map(|value| value.to_utc())
        .map_err(serde::de::Error::custom)
}

impl DockerSampleContext {
    pub fn new(
        recording_source: &str,
        kind: DockerSampleKind,
        offset_seconds: u64,
        sampled_at: DateTime<Utc>,
        metric: Sort,
        value: Option<u64>,
    ) -> Result<Self> {
        let recording_name = recording_source
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned();
        let sample = Self {
            recording_name,
            kind,
            offset_seconds,
            sampled_at,
            metric,
            value,
            recorded_verdict: None,
        };
        sample.window()?;
        Ok(sample)
    }

    fn window(&self) -> Result<LogRange> {
        let name = &self.recording_name;
        ensure!(
            !matches!(name.trim(), "" | "." | "..")
                && name.len() <= MAX_RECORDING_NAME_BYTES
                && !name.contains(['/', '\\', ':'])
                && !name.chars().any(char::is_control)
                && crate::diagnostic_text::safe_text(name) == *name,
            "Invalid Docker recording name"
        );
        ensure!(
            self.kind != DockerSampleKind::ObservedPeak || self.value.is_some(),
            "A Docker peak sample requires an observed metric value"
        );
        if let Some(verdict) = &self.recorded_verdict {
            verdict.validate_sample(self.kind)?;
        }
        LogRange::around_sample(self.sampled_at).context("Invalid Docker sample timestamp")
    }

    fn validate_range(&self, range: LogRange) -> Result<()> {
        ensure!(
            self.window()? == range,
            "Docker sample timestamp does not match the capture window"
        );
        Ok(())
    }

    fn validate_header(
        &self,
        source: &str,
        container_id: Option<&str>,
        scope: Scope,
    ) -> Result<()> {
        let id = container_id.context("A Docker sample requires a full container ID")?;
        let source_id = source
            .strip_prefix(DOCKER_LOGS_SOURCE_PREFIX)
            .or_else(|| source.strip_prefix(DOCKER_EVENTS_SOURCE_PREFIX));
        ensure!(
            source_id == Some(id) && ContainerId::parse(id.into()).is_ok(),
            "A Docker sample requires a matching full container ID and Docker source"
        );
        let Scope::Range(range) = scope else {
            bail!("A Docker sample requires a bounded capture window");
        };
        self.validate_range(range)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WatchRound {
    pub watch_name: String,
    pub watch_sha256: String,
    pub round: NonZeroUsize,
    completed_at: String,
}

impl WatchRound {
    pub(crate) fn new(
        label: &str,
        watch_sha256: &str,
        round: NonZeroUsize,
        completed_at: DateTime<Utc>,
    ) -> Self {
        let name = label.rsplit(['/', '\\']).next().unwrap_or_default().trim();
        let watch_name = if name.is_empty() { "Saved watch" } else { name };
        Self {
            watch_name: crate::diagnostic_text::safe_text(watch_name)
                .replace('\t', " ")
                .chars()
                .take(MAX_WATCH_NAME_BYTES / 4)
                .collect(),
            watch_sha256: watch_sha256.to_owned(),
            round,
            completed_at: completed_at.to_rfc3339(),
        }
    }

    fn validate(&self, scope: Scope, journal: bool) -> Result<()> {
        let Scope::Range(range) = scope else {
            bail!("A watch round requires a ranged SSH journal");
        };
        let (from, before) = range.bounds();
        let completed_at = self.completion()?;
        ensure!(
            journal && from <= completed_at && completed_at < before,
            "The watch round must complete inside its journal window"
        );
        ensure!(
            !self.watch_name.trim().is_empty()
                && self.watch_name.len() <= MAX_WATCH_NAME_BYTES
                && !self.watch_name.chars().any(char::is_control),
            "Invalid SSH Health watch label"
        );
        ensure!(
            self.watch_sha256.len() == 64
                && self
                    .watch_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "Invalid SSH Health watch SHA-256"
        );
        Ok(())
    }

    pub fn caption(&self) -> String {
        format!(
            "Watch {} · Round {}",
            crate::diagnostic_text::safe_text(&self.watch_name),
            self.round
        )
    }

    pub fn local_completion(&self) -> String {
        self.completion().map_or_else(
            |_| self.completed_at.clone(),
            |time| time.with_timezone(&Local).to_rfc3339(),
        )
    }

    pub(crate) fn completion(&self) -> Result<DateTime<Utc>> {
        Ok(DateTime::parse_from_rfc3339(&self.completed_at)
            .context("Invalid SSH Health watch completion time")?
            .to_utc())
    }
}

fn is_magic(prefix: &[u8]) -> bool {
    prefix
        .strip_prefix(MAGIC.as_bytes())
        .is_some_and(|end| end.starts_with(b"\n") || end.starts_with(b"\r\n"))
}

pub fn has_magic(path: &Path) -> io::Result<bool> {
    let mut prefix = Vec::new();
    File::open(path)?
        .take((MAGIC.len() + 2) as u64)
        .read_to_end(&mut prefix)?;
    Ok(is_magic(&prefix))
}

impl Header {
    pub fn is_docker_events(&self) -> bool {
        self.source.starts_with(DOCKER_EVENTS_SOURCE_PREFIX)
    }

    pub fn shortened_label(&self) -> &'static str {
        retention_labels(self.scope, &self.source).1
    }

    /// Writes the shared metadata between the document title and its body.
    pub fn write_metadata(&self, mut output: impl Write, clock_label: &str) -> io::Result<()> {
        writeln!(output, "SSH {}", self.endpoint)?;
        writeln!(output, "{}", self.source)?;
        if let Some(id) = &self.container_id {
            writeln!(output, "Container ID {id}")?;
        }
        if self.severity != JournalSeverity::All {
            writeln!(output, "{JOURNAL_SEVERITY_PREFIX}{}", self.severity.label())?;
        }
        if let Some(boot) = &self.boot {
            writeln!(output, "{JOURNAL_BOOT_PREFIX}{}", boot.as_str())?;
        }
        if let Some(round) = &self.watch_round {
            round
                .validate(self.scope, is_journal(&self.source))
                .map_err(io::Error::other)?;
            write!(output, "{WATCH_ROUND_PREFIX}")?;
            serde_json::to_writer(&mut output, round).map_err(io::Error::other)?;
            writeln!(output)?;
        }
        if let Some(sample) = &self.docker_sample {
            sample
                .validate_header(&self.source, self.container_id.as_deref(), self.scope)
                .map_err(io::Error::other)?;
            write!(output, "{DOCKER_SAMPLE_PREFIX}")?;
            serde_json::to_writer(&mut output, sample).map_err(io::Error::other)?;
            writeln!(output)?;
        }
        match self.scope {
            Scope::Range(range) => {
                let (from, before) = range.bounds();
                let format = |time: DateTime<chrono::Utc>| time.with_timezone(&Local).to_rfc3339();
                writeln!(output, "From {} · Before {}", format(from), format(before))?;
            }
            Scope::Retained => writeln!(output, "Retained live output")?,
            Scope::Recent => writeln!(output, "Recent entries")?,
            Scope::SftpFile => writeln!(output, "{SFTP_FILE_SCOPE}")?,
        }
        writeln!(output, "{clock_label}")?;
        let (drop_suffix, shortened_label) = retention_labels(self.scope, &self.source);
        if self.dropped != 0 {
            let suffix = drop_suffix.ok_or_else(|| io::Error::other(COMPOSE_OFFSET_ERROR))?;
            writeln!(output, "{}{suffix}", self.dropped)?;
        }
        if self.shortened {
            writeln!(output, "{shortened_label}")?;
        }
        Ok(())
    }

    /// Writes the header for a captured file whose body keeps the original bytes.
    pub fn write_sftp_preamble(mut output: impl Write, endpoint: &str, path: &str) -> Result<()> {
        use crate::diagnostic_text::safe_text;
        ensure!(
            !endpoint.is_empty() && !path.is_empty(),
            "Missing SFTP log source"
        );
        let header = Self {
            endpoint: safe_text(endpoint),
            source: format!("{SFTP_SOURCE_PREFIX}{}", safe_text(path)),
            container_id: None,
            severity: JournalSeverity::All,
            boot: None,
            watch_round: None,
            docker_sample: None,
            scope: Scope::SftpFile,
            clock: Clock::Original,
            dropped: 0,
            shortened: false,
            body_offset: 0,
        };
        let mut preamble = Vec::new();
        writeln!(&mut preamble, "{MAGIC}")?;
        header.write_metadata(&mut preamble, header.clock.label())?;
        writeln!(&mut preamble)?;
        ensure!(
            preamble.len() <= MAX_HEADER_BYTES,
            "The SSH log snapshot header exceeds its size limit"
        );
        output.write_all(&preamble)?;
        Ok(())
    }

    /// Reads the bounded metadata at the start of a snapshot and leaves the
    /// input positioned at the first log byte.
    pub fn read(input: &mut impl BufRead) -> Result<Self> {
        let mut offset = 0;
        let mut line = || read_line(input, &mut offset);
        ensure!(line()? == MAGIC, "Choose an exported SSH log snapshot");
        let endpoint = line()?;
        let endpoint = endpoint
            .strip_prefix("SSH ")
            .filter(|name| !name.is_empty())
            .context("Invalid SSH log endpoint")?
            .to_owned();
        let source = line()?;
        let journal = is_journal(&source);
        let docker_logs = source.starts_with(DOCKER_LOGS_SOURCE_PREFIX);
        let compose_logs = is_compose_logs(&source);
        let docker_events = source.strip_prefix(DOCKER_EVENTS_SOURCE_PREFIX);
        let sftp = source
            .strip_prefix(SFTP_SOURCE_PREFIX)
            .is_some_and(|path| !path.is_empty());
        ensure!(
            journal || docker_logs || compose_logs || docker_events.is_some() || sftp,
            "Invalid SSH log source"
        );

        let mut label = line()?;
        let container_id = if let Some(id) = label.strip_prefix("Container ID ") {
            ensure!(
                docker_logs || docker_events.is_some(),
                "Unexpected container ID"
            );
            ensure!(
                id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "Invalid container ID"
            );
            let id = id.to_owned();
            label = line()?;
            Some(id)
        } else {
            None
        };
        let severity = if let Some(value) = label.strip_prefix(JOURNAL_SEVERITY_PREFIX) {
            ensure!(journal, "Unexpected journal severity");
            let severity = JournalSeverity::OPTIONS
                .into_iter()
                .find(|severity| severity.label() == value)
                .context("Invalid journal severity")?;
            label = line()?;
            severity
        } else {
            JournalSeverity::All
        };
        let boot = if let Some(value) = label.strip_prefix(JOURNAL_BOOT_PREFIX) {
            ensure!(journal, "Unexpected journal boot");
            let id = JournalBootId::parse(value)?;
            label = line()?;
            Some(id)
        } else {
            None
        };
        let watch_round = if let Some(value) = label.strip_prefix(WATCH_ROUND_PREFIX) {
            let round: WatchRound =
                serde_json::from_str(value).context("Invalid watch round metadata")?;
            label = line()?;
            Some(round)
        } else {
            None
        };
        let docker_sample = if let Some(value) = label.strip_prefix(DOCKER_SAMPLE_PREFIX) {
            ensure!(
                value.len() <= MAX_DOCKER_SAMPLE_BYTES,
                "Docker sample metadata is too long"
            );
            let sample: DockerSampleContext =
                serde_json::from_str(value).context("Invalid Docker sample metadata")?;
            label = line()?;
            Some(sample)
        } else {
            None
        };
        let scope = match label.as_str() {
            "Retained live output" => Scope::Retained,
            "Recent entries" => Scope::Recent,
            SFTP_FILE_SCOPE => Scope::SftpFile,
            label => {
                let (from, before) = label
                    .strip_prefix("From ")
                    .and_then(|value| value.split_once(" · Before "))
                    .context("Invalid SSH log range")?;
                Scope::Range(LogRange::new(
                    DateTime::parse_from_rfc3339(from)
                        .context("Invalid SSH log range start")?
                        .to_utc(),
                    DateTime::parse_from_rfc3339(before)
                        .context("Invalid SSH log range end")?
                        .to_utc(),
                )?)
            }
        };
        ensure!(
            sftp == (scope == Scope::SftpFile),
            "Invalid SSH log source and scope"
        );
        if let Some(id) = docker_events {
            ensure!(
                container_id.as_deref() == Some(id) && matches!(scope, Scope::Range(_)),
                "Docker event snapshots require a matching container ID and time range"
            );
        }
        if let Some(round) = &watch_round {
            round.validate(scope, journal)?;
        }
        if let Some(sample) = &docker_sample {
            sample.validate_header(&source, container_id.as_deref(), scope)?;
        }
        let clock = match line()?.as_str() {
            value if value == Clock::Windows.label() => Clock::Windows,
            value if value == Clock::Original.label() => Clock::Original,
            _ => bail!("Invalid SSH log timestamp display"),
        };

        let mut label = line()?;
        let mut dropped = 0;
        let (drop_suffix, shortened_label) = retention_labels(scope, &source);
        let omitted = label
            .strip_suffix(DROPPED_LIVE_LINES)
            .or_else(|| label.strip_suffix(drop_suffix?));
        if let Some(number) = omitted {
            dropped = number
                .parse()
                .context("Invalid dropped SSH log line count")?;
            label = line()?;
        }
        let shortened = label == SHORTENED_LIVE_LINES || label == shortened_label;
        if shortened {
            label = line()?;
        }
        ensure!(label.is_empty(), "Invalid SSH log header terminator");
        ensure!(
            !sftp || (dropped == 0 && !shortened),
            "Unexpected SFTP log retention metadata"
        );
        ensure!(
            drop_suffix.is_some() || dropped == 0,
            "{COMPOSE_OFFSET_ERROR}"
        );

        Ok(Self {
            endpoint,
            source,
            container_id,
            severity,
            boot,
            watch_round,
            docker_sample,
            scope,
            clock,
            dropped,
            shortened,
            body_offset: offset as u64,
        })
    }
}

fn is_journal(source: &str) -> bool {
    matches!(source, SYSTEM_JOURNAL_SOURCE | KERNEL_JOURNAL_SOURCE)
        || source.starts_with("Systemd journal for ")
}

fn is_compose_logs(source: &str) -> bool {
    source
        .strip_prefix(COMPOSE_LOGS_SOURCE_PREFIX)
        .is_some_and(|name| !name.trim().is_empty())
}

fn retention_labels(scope: Scope, source: &str) -> (Option<&'static str>, &'static str) {
    match scope {
        Scope::Recent if is_journal(source) => (Some(OMITTED_JOURNAL_LINES), OMITTED_JOURNAL_TAIL),
        Scope::Recent if source.starts_with(DOCKER_LOGS_SOURCE_PREFIX) => {
            (Some(OMITTED_DOCKER_LINES), OMITTED_DOCKER_TAIL)
        }
        Scope::Recent | Scope::Range(_) if is_compose_logs(source) => {
            (None, OMITTED_COMPOSE_OUTPUT)
        }
        _ => (Some(DROPPED_LIVE_LINES), SHORTENED_LIVE_LINES),
    }
}

fn read_line(input: &mut impl BufRead, offset: &mut usize) -> Result<String> {
    let mut bytes = Vec::new();
    let left = MAX_HEADER_BYTES - *offset;
    let read = input.take(left as u64).read_until(b'\n', &mut bytes)?;
    ensure!(
        read != 0 && bytes.last() == Some(&b'\n'),
        "Incomplete or oversized SSH log header"
    );
    *offset += read;
    bytes.pop();
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes).context("Invalid UTF-8 in SSH log header")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_compose_log_headers_reopen_with_coverage_and_without_a_global_offset() -> Result<()> {
        let range = LogRange::new(
            DateTime::parse_from_rfc3339("2026-07-10T12:00:00Z")?.to_utc(),
            DateTime::parse_from_rfc3339("2026-07-10T12:02:00Z")?.to_utc(),
        )?;
        let write = |header: &Header| -> Result<String> {
            let mut bytes = Vec::new();
            writeln!(bytes, "{MAGIC}")?;
            header.write_metadata(&mut bytes, header.clock.label())?;
            writeln!(bytes, "\n[web] retained entry")?;
            Ok(String::from_utf8(bytes)?)
        };
        for (scope, name) in [
            (Scope::Recent, "edge-prod (2 of 2 containers read)"),
            (
                Scope::Range(range),
                "edge-prod · web (1 of 2 containers read)",
            ),
        ] {
            let header = Header {
                endpoint: "dev@example:22".into(),
                source: format!("{COMPOSE_LOGS_SOURCE_PREFIX}{name}"),
                container_id: None,
                severity: JournalSeverity::All,
                boot: None,
                watch_round: None,
                docker_sample: None,
                scope,
                clock: Clock::Original,
                dropped: 0,
                shortened: true,
                body_offset: 0,
            };
            let saved = write(&header)?;
            assert!(saved.contains("Some Docker Compose log output was omitted\n\n"));
            let mut input = saved.as_bytes();
            let reopened = Header::read(&mut input)?;
            assert_eq!(reopened.scope, scope);
            assert_eq!(reopened.source, header.source);
            assert_eq!(reopened.dropped, 0);
            assert!(reopened.shortened);
            assert_eq!(input, b"[web] retained entry\n");

            let legacy = saved.replace(OMITTED_COMPOSE_OUTPUT, SHORTENED_LIVE_LINES);
            assert!(Header::read(&mut legacy.as_bytes())?.shortened);
            let bad_offset = saved.replace(
                OMITTED_COMPOSE_OUTPUT,
                "3 earlier live lines dropped\nSome live lines were shortened",
            );
            assert!(Header::read(&mut bad_offset.as_bytes()).is_err());

            let live = write(&Header {
                scope: Scope::Retained,
                dropped: 3,
                ..header
            })?;
            assert!(
                live.contains("3 earlier live lines dropped\nSome live lines were shortened\n")
            );
            assert_eq!(Header::read(&mut live.as_bytes())?.dropped, 3);
        }
        Ok(())
    }

    #[test]
    fn watch_round_provenance_round_trips_and_requires_a_matching_journal_range() -> Result<()> {
        let from = DateTime::parse_from_rfc3339("2026-11-01T01:29:50-07:00")?.to_utc();
        let before = DateTime::parse_from_rfc3339("2026-11-01T01:30:20-07:00")?.to_utc();
        let completed = DateTime::parse_from_rfc3339("2026-11-01T01:30:05.240-07:00")?.to_utc();
        let hash = "a".repeat(64);
        let watch = WatchRound::new(
            "C:\\private\\rollout.json",
            &hash,
            NonZeroUsize::new(2).unwrap(),
            completed,
        );
        let mut header = Header {
            endpoint: "ops@example:22".into(),
            source: SYSTEM_JOURNAL_SOURCE.into(),
            container_id: None,
            severity: JournalSeverity::Warning,
            boot: None,
            watch_round: Some(watch.clone()),
            docker_sample: None,
            scope: Scope::Range(LogRange::new(from, before)?),
            clock: Clock::Original,
            dropped: 0,
            shortened: false,
            body_offset: 0,
        };
        let mut snapshot = Vec::new();
        writeln!(snapshot, "{MAGIC}")?;
        header.write_metadata(&mut snapshot, header.clock.label())?;
        writeln!(snapshot, "\nfirst journal entry")?;
        let mut input = snapshot.as_slice();
        let decoded = Header::read(&mut input)?;
        assert_eq!(decoded.watch_round, Some(watch));
        assert_eq!(decoded.scope, header.scope);
        assert_eq!(decoded.severity, JournalSeverity::Warning);
        assert_eq!(input, b"first journal entry\n");
        assert!(!String::from_utf8_lossy(&snapshot).contains("private"));

        let text = String::from_utf8(snapshot)?;
        let non_journal = text.replace(SYSTEM_JOURNAL_SOURCE, "Docker logs for web");
        assert!(Header::read(&mut non_journal.as_bytes()).is_err());
        let invalid_hash = text.replace(&hash, "not-a-digest");
        assert!(Header::read(&mut invalid_hash.as_bytes()).is_err());
        header.watch_round.as_mut().unwrap().completed_at = before.to_rfc3339();
        assert!(
            header
                .write_metadata(Vec::new(), header.clock.label())
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn sftp_preamble_round_trips_with_literal_source_metadata() -> Result<()> {
        let mut snapshot = Vec::new();
        Header::write_sftp_preamble(&mut snapshot, "dev@[2001:db8::1]:22", "/logs/a\nb")?;
        let body = b"2026-11-01T01:30:00-07:00 first\r\nlast";
        snapshot.extend_from_slice(body);
        let mut input = snapshot.as_slice();
        let header = Header::read(&mut input)?;
        assert_eq!(header.endpoint, "dev@[2001:db8::1]:22");
        assert_eq!(header.source, "SFTP log /logs/a\\nb");
        assert_eq!(header.scope, Scope::SftpFile);
        assert_eq!(header.clock, Clock::Original);
        assert_eq!(header.dropped, 0);
        assert_eq!(input, body);
        assert_eq!(&snapshot[header.body_offset as usize..], body);

        let invalid = format!(
            "{MAGIC}\nSSH dev@example:22\nSystem journal\n{SFTP_FILE_SCOPE}\n{}\n\n",
            Clock::Original.label()
        );
        assert!(Header::read(&mut invalid.as_bytes()).is_err());
        assert!(
            Header::write_sftp_preamble(
                Vec::new(),
                "dev@example:22",
                &"x".repeat(MAX_HEADER_BYTES)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn reads_legacy_scope_and_locates_the_first_body_byte() {
        let text = concat!(
            "w11term SSH log snapshot\r\nSSH test@example:22\r\n",
            "Systemd journal for worker.service\r\nRetained live output\r\n",
            "Original log timestamps\r\n15 earlier live lines dropped\r\n",
            "Some live lines were shortened\r\n\r\n",
            "2026-07-01T00:05:00Z    Snow 雪\r\n"
        );
        assert!(is_magic(text.as_bytes()));
        let mut input = text.as_bytes();
        let parsed = Header::read(&mut input).unwrap();
        assert_eq!(parsed.endpoint, "test@example:22");
        assert_eq!(parsed.source, "Systemd journal for worker.service");
        assert_eq!(parsed.severity, JournalSeverity::All);
        assert!(parsed.boot.is_none());
        assert_eq!(parsed.scope, Scope::Retained);
        assert_eq!(parsed.clock, Clock::Original);
        assert_eq!(parsed.dropped, 15);
        assert!(parsed.shortened);
        assert_eq!(&text.as_bytes()[parsed.body_offset as usize..], input);
        assert!(input.starts_with(b"2026-07-01"));
    }

    #[test]
    fn reads_journal_severity_and_rejects_invalid_metadata() {
        let read = |source: &str, severity: &str| {
            let text = format!(
                "{MAGIC}\nSSH test@example:22\n{source}\n{JOURNAL_SEVERITY_PREFIX}{severity}\nRecent entries\n{}\n\nbody",
                Clock::Original.label(),
            );
            Header::read(&mut text.as_bytes())
        };
        for source in [
            SYSTEM_JOURNAL_SOURCE,
            KERNEL_JOURNAL_SOURCE,
            "Systemd journal for worker.service",
        ] {
            let parsed = read(source, JournalSeverity::Warning.label()).unwrap();
            assert_eq!(parsed.severity, JournalSeverity::Warning);
            assert_eq!(parsed.scope, Scope::Recent);
        }
        assert!(read(SYSTEM_JOURNAL_SOURCE, "invalid").is_err());
        assert!(read("Docker logs for web", JournalSeverity::Warning.label()).is_err());
    }

    #[test]
    fn reads_the_stable_boot_id_from_filtered_snapshots() {
        let id = "9bad41f738254cc5b7e928eba53a1615";
        let read = |source: &str, severity_line: &str, boot: &str| {
            let text = format!(
                "{MAGIC}\nSSH test@example:22\n{source}\n{severity_line}{JOURNAL_BOOT_PREFIX}{boot}\nRecent entries\n{}\n\nbody",
                Clock::Original.label()
            );
            Header::read(&mut text.as_bytes())
        };
        let severity = format!("{JOURNAL_SEVERITY_PREFIX}Warnings and above\n");
        let header = read(SYSTEM_JOURNAL_SOURCE, &severity, id).unwrap();
        assert_eq!(header.boot.as_ref().map(JournalBootId::as_str), Some(id));
        assert_eq!(header.severity, JournalSeverity::Warning);
        assert!(read(SYSTEM_JOURNAL_SOURCE, &severity, "previous").is_err());
        let header = read("Systemd journal for worker.service", "", id).unwrap();
        assert_eq!(header.boot.as_ref().map(JournalBootId::as_str), Some(id));
        assert_eq!(header.severity, JournalSeverity::All);
        assert!(read("Docker logs for web", "", id).is_err());
    }

    #[test]
    fn reads_docker_bounds_in_their_recorded_offsets() {
        let id = "a".repeat(64);
        let text = format!(
            "{MAGIC}\nSSH test@example:22\nDocker logs for web\nContainer ID {id}\n\
             From 2026-11-01T01:55:00-07:00 · Before 2026-11-01T01:05:00-08:00\n\
             {}\n\ndocker log\n",
            Clock::Windows.label()
        );
        let mut input = text.as_bytes();
        let parsed = Header::read(&mut input).unwrap();
        assert_eq!(parsed.container_id.as_deref(), Some(id.as_str()));
        assert!(parsed.docker_sample.is_none());
        assert_eq!(parsed.clock, Clock::Windows);
        let Scope::Range(range) = parsed.scope else {
            panic!("expected a historical range");
        };
        let (from, before) = range.bounds();
        assert_eq!((before - from).num_minutes(), 10);
        assert_eq!(input, b"docker log\n");
    }

    #[test]
    fn docker_event_metadata_requires_an_exact_container_id_and_range() {
        let id = "a".repeat(64);
        let other = "b".repeat(64);
        let range = "From 2026-07-10T12:00:00Z · Before 2026-07-10T12:05:00Z";
        let read = |id_line: &str, scope: &str| {
            let text = format!(
                "{MAGIC}\nSSH test@example:22\n{DOCKER_EVENTS_SOURCE_PREFIX}{id}\n{id_line}{scope}\n{}\n\n",
                Clock::Windows.label(),
            );
            Header::read(&mut text.as_bytes())
        };
        assert!(read(&format!("Container ID {id}\n"), range).is_ok());
        assert!(read("", range).is_err());
        assert!(read(&format!("Container ID {other}\n"), range).is_err());
        assert!(read(&format!("Container ID {id}\n"), "Recent entries").is_err());
    }

    #[test]
    fn docker_sample_metadata_is_bounded_and_requires_exact_docker_evidence() -> Result<()> {
        let id = "a".repeat(64);
        let sampled_at =
            DateTime::parse_from_rfc3339("2026-11-01T01:30:05.240889001-07:00")?.to_utc();
        let sample = DockerSampleContext::new(
            r"D:\private\before.json",
            DockerSampleKind::Trend,
            25,
            sampled_at,
            Sort::Cpu,
            None,
        )?;
        assert_eq!(sample.recording_name, "before.json");
        assert!(
            DockerSampleContext::new(
                "before.json",
                DockerSampleKind::ObservedPeak,
                25,
                sampled_at,
                Sort::Cpu,
                None
            )
            .is_err()
        );
        assert!(
            DockerSampleContext::new(
                "..",
                DockerSampleKind::Trend,
                25,
                sampled_at,
                Sort::Cpu,
                None
            )
            .is_err()
        );
        let docker = format!("{DOCKER_LOGS_SOURCE_PREFIX}{id}");
        let container = format!("Container ID {id}\n");
        let (from, before) = LogRange::around_sample(sampled_at).unwrap().bounds();
        let range = format!(
            "From {} · Before {}",
            from.to_rfc3339(),
            before.to_rfc3339()
        );
        let read = |source: &str, id_line: &str, range: &str, json: &str| {
            let text = format!(
                "{MAGIC}\nSSH ops@example:22\n{source}\n{id_line}{DOCKER_SAMPLE_PREFIX}{json}\n{range}\n{}\n\n",
                Clock::Original.label()
            );
            Header::read(&mut text.as_bytes())
        };
        let json = serde_json::to_string(&sample)?;
        assert_eq!(
            read(&docker, &container, &range, &json)?.docker_sample,
            Some(sample.clone())
        );
        assert!(read(&docker, "", &range, &json).is_err());
        assert!(read("Docker logs for same-name", &container, &range, &json).is_err());
        assert!(read(SYSTEM_JOURNAL_SOURCE, "", &range, &json).is_err());
        assert!(read("SFTP log /remote.log", "", SFTP_FILE_SCOPE, &json).is_err());
        assert!(read(&docker, &container, "Recent entries", &json).is_err());

        let mut malformed = sample;
        malformed.sampled_at += chrono::TimeDelta::seconds(1);
        assert!(
            read(
                &docker,
                &container,
                &range,
                &serde_json::to_string(&malformed)?
            )
            .is_err()
        );
        malformed.sampled_at = sampled_at;
        malformed.recording_name = String::from("outside/before.json");
        assert!(
            read(
                &docker,
                &container,
                &range,
                &serde_json::to_string(&malformed)?
            )
            .is_err()
        );
        malformed.recording_name = "x".repeat(MAX_DOCKER_SAMPLE_BYTES);
        assert!(
            read(
                &docker,
                &container,
                &range,
                &serde_json::to_string(&malformed)?
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn bounds_header_reads_and_requires_a_separator() {
        assert!(!is_magic(b"w11term SSH log snapshot extra\n"));
        let text = format!("{MAGIC}\nSSH {}\n\n", "x".repeat(MAX_HEADER_BYTES));
        let mut input = text.as_bytes();
        assert!(Header::read(&mut input).is_err());
        assert_eq!(text.len() - input.len(), MAX_HEADER_BYTES);
        let missing = b"w11term SSH log snapshot\nSSH example:22\nSystemd journal for demo\nRecent entries\nOriginal log timestamps\n";
        assert!(Header::read(&mut missing.as_slice()).is_err());
    }
}
