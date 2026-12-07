use super::{
    DescriptorHistory, DescriptorUsage, MAX_HANDLES, MAX_TARGET, ProcessHandle, ProcessHandles,
    SocketDetails, sockets, validate_boot_id,
};
use crate::ssh::health::ProcessRecordingEnd;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset};
use serde::Deserialize;
use std::{net::SocketAddr, num::NonZeroU32, path::Path, sync::Arc};

mod export;
pub use export::document;

pub const KIND: &str = "w11term-ssh-process-handles";
pub const VERSION: u32 = 1;
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
const MAX_ENDPOINT_FIELD: usize = 4096;

#[derive(Clone)]
pub struct Snapshot {
    pub observed_at: DateTime<FixedOffset>,
    pub handles: Arc<ProcessHandles>,
    pub descriptor_history: Option<Arc<DescriptorHistory>>,
}

impl Snapshot {
    pub fn termination(&self) -> Option<ProcessRecordingEnd> {
        self.descriptor_history.as_ref()?.termination
    }

    pub fn has_descriptor_details(&self) -> bool {
        self.termination().is_none()
    }

    pub fn boot_id(&self) -> Option<&str> {
        self.handles
            .boot_id
            .as_deref()
            .or_else(|| self.descriptor_history.as_ref()?.boot_id.as_deref())
    }

    fn different_boot(&self, other: &Self) -> bool {
        self.boot_id()
            .zip(other.boot_id())
            .is_some_and(|(left, right)| left != right)
    }
}

pub struct Report {
    pub endpoint: Endpoint,
    pub pid: NonZeroU32,
    pub start_time_ticks: u64,
    pub current: Snapshot,
    pub baseline: Option<Snapshot>,
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub user: String,
    pub port: u16,
}

#[derive(Deserialize)]
struct FileHeader {
    kind: String,
    schema_version: u32,
}

#[derive(Deserialize)]
struct FileReport {
    endpoint: Endpoint,
    process: ProcessIdentity,
    current: FileSnapshot,
    comparison: Option<Comparison>,
}

#[derive(Deserialize)]
struct ProcessIdentity {
    pid: NonZeroU32,
    start_time_ticks: u64,
}

#[derive(Deserialize)]
struct Comparison {
    baseline: FileSnapshot,
}

#[derive(Deserialize)]
struct FileSnapshot {
    sampled_at: String,
    boot_id: Option<String>,
    descriptor_usage: Option<DescriptorUsage>,
    descriptor_history: Option<DescriptorHistory>,
    descriptor_limit_reached: bool,
    socket_scan_limit_reached: bool,
    handles: Vec<FileHandle>,
}

#[derive(Deserialize)]
struct FileHandle {
    number: u32,
    target: Option<String>,
    target_bytes_base64: Option<String>,
    offset: Option<i64>,
    flags_octal: Option<String>,
    mount_id: Option<u64>,
    inode: Option<u64>,
    socket: Option<FileSocket>,
}

#[derive(Deserialize)]
struct FileSocket {
    protocol: String,
    local: SocketAddr,
    peer: Option<SocketAddr>,
    state: Option<String>,
}

impl Report {
    pub(crate) fn document(&self) -> serde_json::Value {
        document(
            (&self.endpoint.host, &self.endpoint.user, self.endpoint.port),
            (self.pid, self.start_time_ticks),
            &self.current,
            self.baseline.as_ref(),
        )
    }

    pub fn open(path: &Path) -> Result<Self> {
        let data = super::super::saved::read_bounded(
            path,
            FILE_LIMIT,
            "SSH process handle report exceeds 16 MiB",
        )?;
        Self::parse(&data)
    }

    pub fn compare([before, after]: [&Path; 2]) -> Result<Self> {
        let before = Self::open(before).context("Opening the Before handle snapshot")?;
        let mut after = Self::open(after).context("Opening the After handle snapshot")?;
        ensure!(
            before.baseline.is_none() && after.baseline.is_none(),
            "Choose two individual handle snapshots. Open a report with an embedded baseline on its own."
        );
        ensure!(
            before.endpoint == after.endpoint,
            "Choose handle snapshots from the same SSH endpoint and user"
        );
        ensure!(
            before.pid == after.pid && before.start_time_ticks == after.start_time_ticks,
            "Choose handle snapshots with the same PID and process start time"
        );
        ensure!(
            !before.current.different_boot(&after.current),
            "The two handle snapshots are from different Linux boots"
        );
        after.baseline = Some(before.current);
        Ok(after)
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        ensure!(
            data.len() as u64 <= FILE_LIMIT,
            "SSH process handle report exceeds 16 MiB"
        );
        let header: FileHeader =
            serde_json::from_slice(data).context("Reading the handle report header")?;
        ensure!(
            header.kind == KIND,
            "Choose a saved SSH process handle report"
        );
        ensure!(
            header.schema_version == VERSION,
            "Unsupported SSH process handle report version {}",
            header.schema_version
        );
        let report: FileReport =
            serde_json::from_slice(data).context("Reading the handle report observations")?;
        ensure!(
            report.endpoint.port != 0
                && !report.endpoint.host.is_empty()
                && report.endpoint.host.len() <= MAX_ENDPOINT_FIELD
                && !report.endpoint.user.is_empty()
                && report.endpoint.user.len() <= MAX_ENDPOINT_FIELD,
            "Invalid SSH endpoint in the handle report"
        );
        let current = report.current.into_snapshot()?;
        let baseline = report
            .comparison
            .map(|comparison| comparison.baseline.into_snapshot())
            .transpose()?;
        if let Some(baseline) = &baseline {
            ensure!(
                !baseline.different_boot(&current),
                "The handle report contains samples from different Linux boots"
            );
        }
        Ok(Self {
            endpoint: report.endpoint,
            pid: report.process.pid,
            start_time_ticks: report.process.start_time_ticks,
            current,
            // The baseline and current observations are authoritative. Recompute the labels.
            baseline,
        })
    }
}

impl FileSnapshot {
    fn into_snapshot(self) -> Result<Snapshot> {
        if let Some(boot_id) = &self.boot_id {
            validate_boot_id(boot_id)?;
        }
        ensure!(
            self.handles.len() <= MAX_HANDLES,
            "Too many descriptors in the handle report"
        );
        let mut entries = self
            .handles
            .into_iter()
            .map(FileHandle::into_handle)
            .collect::<Result<Vec<_>>>()?;
        entries.sort_unstable_by_key(|handle| handle.number);
        ensure!(
            entries
                .windows(2)
                .all(|pair| pair[0].number != pair[1].number),
            "Duplicate descriptor number in the handle report"
        );
        if let Some(usage) = self.descriptor_usage {
            usage.validate(entries.len(), self.descriptor_limit_reached)?;
        }
        let observed_at = DateTime::parse_from_rfc3339(&self.sampled_at)
            .context("Invalid sample time in the handle report")?;
        if let Some(history) = &self.descriptor_history {
            history.validate(self.boot_id.as_deref())?;
            if history.termination.is_some() {
                let latest = history
                    .latest()
                    .context("Missing latest count in the ended descriptor history")?;
                ensure!(
                    entries.is_empty()
                        && self.descriptor_usage == Some(latest.usage)
                        && observed_at == latest.sample_time()?,
                    "The ended descriptor snapshot must contain its last verified count without detail rows"
                );
            }
        }
        Ok(Snapshot {
            observed_at,
            descriptor_history: self.descriptor_history.map(Arc::new),
            handles: Arc::new(ProcessHandles {
                entries,
                boot_id: self.boot_id,
                usage: self.descriptor_usage,
                limited: self.descriptor_limit_reached,
                sockets_limited: self.socket_scan_limit_reached,
                capture_namespace: None,
            }),
        })
    }
}

impl FileHandle {
    fn into_handle(self) -> Result<ProcessHandle> {
        let target = if let Some(original) = &self.target_bytes_base64 {
            ensure!(
                original.len() <= MAX_TARGET.div_ceil(3) * 4,
                "Encoded descriptor target exceeds the report limit"
            );
            STANDARD
                .decode(original)
                .context("Decoding the descriptor target")?
        } else {
            self.target.unwrap_or_default().into_bytes()
        };
        ensure!(
            target.len() <= MAX_TARGET && !target.contains(&0),
            "Invalid descriptor target in the handle report"
        );
        Ok(ProcessHandle {
            number: self.number,
            target,
            offset: self.offset,
            flags: self
                .flags_octal
                .as_deref()
                .map(|flags| u64::from_str_radix(flags, 8))
                .transpose()
                .context("Reading octal descriptor flags")?,
            mount_id: self.mount_id,
            inode: self.inode,
            socket: self.socket.map(FileSocket::into_socket).transpose()?,
        })
    }
}

impl FileSocket {
    fn into_socket(self) -> Result<SocketDetails> {
        let protocol = match self.protocol.as_str() {
            "TCP" => "TCP",
            "UDP" => "UDP",
            _ => anyhow::bail!("Unknown socket protocol in the handle report"),
        };
        let state = self
            .state
            .as_deref()
            .map(|state| {
                (0..=13)
                    .map(sockets::tcp_state)
                    .find(|name| *name == state)
                    .context("Unknown TCP state in the handle report")
            })
            .transpose()?;
        Ok(SocketDetails {
            protocol,
            local: self.local,
            peer: self.peer,
            state,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::process_handles::{DescriptorObservation, OpenFileLimit};
    use crate::ssh::health::{HISTORY_SLOTS, ProcessRecordingEndReason};

    const BOOT: &str = "00000000-1111-2222-3333-444444444444";
    const LAST_SAMPLE: &str = "2026-01-01T12:00:10.123-08:00";

    fn usage(count: u32, complete: bool) -> DescriptorUsage {
        DescriptorUsage {
            count,
            complete,
            soft_limit: Some(OpenFileLimit::Finite(32)),
            hard_limit: Some(OpenFileLimit::Unlimited),
        }
    }

    fn ended_report() -> Report {
        let mut history = DescriptorHistory::default();
        history.boot_id = Some(BOOT.into());
        history.buckets[HISTORY_SLOTS - 8] = Some(DescriptorObservation::new(
            DateTime::parse_from_rfc3339("2026-01-01T12:00:00.123-08:00").unwrap(),
            usage(5, true),
        ));
        let observed_at = DateTime::parse_from_rfc3339(LAST_SAMPLE).unwrap();
        history.buckets[HISTORY_SLOTS - 6] =
            Some(DescriptorObservation::new(observed_at, usage(0, false)));
        history
            .finish_early(ProcessRecordingEnd {
                sample_index: 5,
                reason: ProcessRecordingEndReason::NoLongerVisible,
            })
            .unwrap();
        Report {
            endpoint: Endpoint {
                host: "fixture".into(),
                user: "ops".into(),
                port: 22,
            },
            pid: NonZeroU32::new(42).unwrap(),
            start_time_ticks: 123,
            current: Snapshot {
                observed_at,
                handles: Arc::new(ProcessHandles {
                    entries: Vec::new(),
                    boot_id: Some(BOOT.into()),
                    usage: Some(usage(0, false)),
                    limited: true,
                    sockets_limited: false,
                    capture_namespace: None,
                }),
                descriptor_history: Some(Arc::new(history)),
            },
            baseline: None,
        }
    }

    #[test]
    fn ended_descriptor_history_retains_exact_latest_count_and_existing_gaps() {
        let document = ended_report().document();
        let opened = Report::parse(&serde_json::to_vec(&document).unwrap()).unwrap();
        let snapshot = &opened.current;
        let history = snapshot.descriptor_history.as_ref().unwrap();
        assert_eq!(snapshot.termination().unwrap().sample_index, 5);
        assert!(!snapshot.has_descriptor_details());
        assert_eq!(snapshot.boot_id(), Some(BOOT));
        assert_eq!(
            snapshot.observed_at,
            DateTime::parse_from_rfc3339(LAST_SAMPLE).unwrap()
        );
        assert!(snapshot.handles.limited);
        assert!(snapshot.handles.usage == Some(usage(0, false)));
        assert!(
            history.buckets[..HISTORY_SLOTS - 3]
                .iter()
                .all(Option::is_none)
        );
        assert!(history.buckets[HISTORY_SLOTS - 2].is_none());
        assert_eq!(history.complete_counts()[HISTORY_SLOTS - 3], Some(5));
        assert_eq!(history.complete_counts()[HISTORY_SLOTS - 1], None);
        assert!(history.latest().unwrap().usage == usage(0, false));

        let mut invalid = document.clone();
        invalid["current"]["descriptor_history"]["termination"]["sample_index"] =
            serde_json::json!(2);
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        let mut invalid = document.clone();
        invalid["current"]["descriptor_usage"]["count"] = serde_json::json!(1);
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        let mut invalid = document;
        invalid["current"]["sampled_at"] = serde_json::json!("2026-01-01T12:00:25.123-08:00");
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }

    #[test]
    fn ended_descriptor_histories_can_be_paired_with_a_snapshot_without_a_descriptor_diff() {
        let ended = ended_report();
        let mut detailed = ended_report();
        detailed.current.descriptor_history = None;
        detailed.current.handles = Arc::new(ProcessHandles {
            entries: vec![ProcessHandle {
                number: 5,
                target: b"/example".to_vec(),
                offset: None,
                flags: None,
                mount_id: None,
                inode: None,
                socket: None,
            }],
            boot_id: Some(BOOT.into()),
            usage: Some(usage(1, true)),
            limited: false,
            sockets_limited: false,
            capture_namespace: None,
        });

        let dir = tempfile::tempdir().unwrap();
        let before = dir.path().join("before.json");
        let after = dir.path().join("after.json");
        std::fs::write(&before, detailed.document().to_string()).unwrap();
        std::fs::write(&after, ended.document().to_string()).unwrap();
        for paths in [
            [before.as_path(), after.as_path()],
            [after.as_path(), before.as_path()],
        ] {
            let pair = Report::compare(paths).unwrap();
            let document = pair.document();
            assert!(document["comparison"]["descriptors"].is_null());
            let reopened = Report::parse(&serde_json::to_vec(&document).unwrap()).unwrap();
            let baseline = reopened.baseline.unwrap();
            assert_ne!(
                reopened.current.has_descriptor_details(),
                baseline.has_descriptor_details()
            );
            assert_eq!(
                reopened.current.handles.usage.unwrap().count
                    + baseline.handles.usage.unwrap().count,
                1
            );
        }
    }
}
