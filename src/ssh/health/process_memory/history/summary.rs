use super::{HISTORY_INTERVAL, History, Report};
use crate::{
    diagnostic_text::{bytes, markdown_literal as literal, safe_text, ssh_endpoint},
    ssh::health::{
        ProcessRecordingEnd,
        process_memory::{
            CgroupMemory, MemoryValue, PROPORTIONAL, RESIDENT, comparison::CgroupPath, measured,
        },
    },
};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::{Serialize, Serializer};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    num::NonZeroU32,
};

#[derive(Serialize)]
pub struct Summary<'a> {
    kind: &'static str,
    schema_version: u8,
    pub(super) endpoint: Endpoint<'a>,
    pub(super) process: Process,
    bucket_seconds: u64,
    recording_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    termination: Option<ProcessRecordingEnd>,
    pub buckets: Vec<Option<Sample>>,
    pub resident: Series,
    pub proportional: Series,
    pub private_swap: Series,
    pub cgroups: Vec<GroupSeries>,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Endpoint<'a> {
    host: &'a str,
    user: &'a str,
    port: u16,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Process {
    pid: NonZeroU32,
    start_time_ticks: u64,
}

#[derive(Serialize)]
pub struct Sample {
    #[serde(serialize_with = "stamp")]
    sampled_at: DateTime<FixedOffset>,
    pub rss_bytes: Option<u64>,
    pub pss_bytes: Option<u64>,
    pub private_swap_bytes: Option<u64>,
    cgroup: Option<GroupSample>,
}

#[derive(Serialize)]
struct GroupSample {
    path: CgroupPath,
    memory_bytes: Option<u64>,
    swap_bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct GroupSeries {
    pub(super) path: CgroupPath,
    pub memory: Series,
    pub swap: Series,
}

#[derive(Default, Serialize)]
pub struct Series {
    pub(super) measured_buckets: usize,
    pub(super) first: Option<Point>,
    pub(super) peak: Option<Point>,
    pub(super) last: Option<Point>,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Point {
    pub(super) seconds: u64,
    #[serde(serialize_with = "stamp")]
    pub(super) sampled_at: DateTime<FixedOffset>,
    pub(super) bytes: u64,
}

mod analysis;

impl History {
    pub fn summary(&self) -> Summary<'_> {
        Summary::new(self)
    }

    pub fn write_summary_json(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, &self.summary())?;
        writeln!(output)?;
        output.flush()
    }

    pub fn write_summary_markdown(&self, output: impl Write) -> io::Result<()> {
        self.summary().write_markdown(output)
    }
}

impl<'a> Summary<'a> {
    /// Peak timestamps for RSS, PSS, and private swap, in chart order.
    pub fn peak_sample_times(&self) -> [Option<DateTime<FixedOffset>>; 3] {
        [&self.resident, &self.proportional, &self.private_swap]
            .map(|series| series.peak.map(|point| point.sampled_at))
    }

    fn new(history: &'a History) -> Self {
        let first = history.first_reading();
        let (host, user, port) = first.endpoint();
        let (pid, start_time_ticks) = first.identity();
        let mut resident = Series::default();
        let mut proportional = Series::default();
        let mut private_swap = Series::default();
        let mut cgroups = BTreeMap::new();
        let buckets = history
            .buckets
            .iter()
            .enumerate()
            .map(|(index, reading)| {
                let reading = reading.as_ref()?;
                let sample = Sample::new(reading);
                let seconds = index as u64 * HISTORY_INTERVAL.as_secs();
                let time = sample.sampled_at;
                resident.observe(seconds, time, sample.rss_bytes);
                proportional.observe(seconds, time, sample.pss_bytes);
                private_swap.observe(seconds, time, sample.private_swap_bytes);
                if let Some((group, scope)) =
                    sample.cgroup.as_ref().zip(reading.memory.cgroup.as_deref())
                {
                    let series =
                        cgroups
                            .entry(scope.path.as_slice())
                            .or_insert_with(|| GroupSeries {
                                path: group.path.clone(),
                                memory: Series::default(),
                                swap: Series::default(),
                            });
                    series.memory.observe(seconds, time, group.memory_bytes);
                    series.swap.observe(seconds, time, group.swap_bytes);
                }
                Some(sample)
            })
            .collect();
        Self {
            kind: "w11term-ssh-process-memory-history-summary",
            schema_version: 1,
            endpoint: Endpoint { host, user, port },
            process: Process {
                pid,
                start_time_ticks,
            },
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            recording_seconds: history.recording_seconds,
            termination: history.termination(),
            buckets,
            resident,
            proportional,
            private_swap,
            cgroups: cgroups.into_values().collect(),
        }
    }

    fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        let endpoint = ssh_endpoint(self.endpoint.user, self.endpoint.host, self.endpoint.port);
        writeln!(output, "# SSH process memory history\n")?;
        writeln!(output, "- SSH endpoint {}", literal(&safe_text(&endpoint)))?;
        writeln!(
            output,
            "- PID {} · Start tick {}",
            self.process.pid, self.process.start_time_ticks
        )?;
        let duration = if self.termination.is_some() {
            "Requested"
        } else {
            "Recorded"
        };
        writeln!(
            output,
            "- {duration} {} s in {} scheduled buckets",
            self.recording_seconds,
            self.buckets.len()
        )?;
        if let Some(end) = self.termination {
            writeln!(output, "- {}", end.label())?;
        }
        writeln!(output)?;
        writeln!(output, "## First, peak, and last measured values\n")?;
        for (label, series) in [
            ("RSS", &self.resident),
            ("PSS", &self.proportional),
            ("Private swap", &self.private_swap),
        ] {
            writeln!(output, "- {label} · {}", series.display())?;
        }
        for group in &self.cgroups {
            writeln!(
                output,
                "- Cgroup {} memory · {}",
                literal(&group.path.text),
                group.memory.display()
            )?;
            writeln!(
                output,
                "- Cgroup {} swap · {}",
                literal(&group.path.text),
                group.swap.display()
            )?;
        }
        writeln!(output, "\n## Samples\n")?;
        for (index, sample) in self.buckets.iter().enumerate() {
            let seconds = index as u64 * self.bucket_seconds;
            let Some(sample) = sample else {
                writeln!(output, "- +{seconds} s · No reading")?;
                continue;
            };
            let time = sample
                .sampled_at
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z");
            write!(
                output,
                "- +{seconds} s · {time} · RSS {} · PSS {} · Private swap {}",
                reading(sample.rss_bytes),
                reading(sample.pss_bytes),
                reading(sample.private_swap_bytes)
            )?;
            if let Some(group) = &sample.cgroup {
                write!(
                    output,
                    " · Cgroup {} memory {} · Swap {}",
                    literal(&group.path.text),
                    reading(group.memory_bytes),
                    reading(group.swap_bytes)
                )?;
            }
            writeln!(output)?;
        }
        output.flush()
    }
}

impl GroupSeries {
    pub fn path_label(&self) -> &str {
        &self.path.text
    }
}

impl Sample {
    fn new(report: &Report) -> Self {
        let memory = &report.memory;
        let resident = |field| {
            measured(&RESIDENT, &memory.resident)
                .find_map(|((name, _), value)| (name == field).then_some(value))
        };
        Self {
            sampled_at: report.sampled_at,
            rss_bytes: resident("VmRSS"),
            pss_bytes: measured(&PROPORTIONAL, &memory.rollup)
                .find_map(|((name, _), value)| (name == "Pss").then_some(value)),
            private_swap_bytes: resident("VmSwap"),
            cgroup: memory.cgroup.as_deref().map(GroupSample::new),
        }
    }
}

impl GroupSample {
    fn new(group: &CgroupMemory) -> Self {
        let mut memory_bytes = None;
        let mut swap_bytes = None;
        for ((field, _), value) in group.size_fields() {
            let MemoryValue::Bytes(value) = value else {
                continue;
            };
            match field {
                "memory.current" => memory_bytes = Some(value),
                "memory.swap.current" => swap_bytes = Some(value),
                _ => {}
            }
        }
        Self {
            path: CgroupPath::new(&group.path),
            memory_bytes,
            swap_bytes,
        }
    }
}

impl Series {
    pub fn peak_bytes(&self) -> Option<u64> {
        self.peak.map(|point| point.bytes)
    }

    pub fn peak_bucket(&self) -> Option<usize> {
        self.peak
            .map(|point| (point.seconds / HISTORY_INTERVAL.as_secs()) as usize)
    }

    fn observe(&mut self, seconds: u64, sampled_at: DateTime<FixedOffset>, value: Option<u64>) {
        let Some(bytes) = value else { return };
        let point = Point {
            seconds,
            sampled_at,
            bytes,
        };
        self.measured_buckets += 1;
        self.first.get_or_insert(point);
        if self.peak.is_none_or(|peak| point.bytes > peak.bytes) {
            self.peak = Some(point);
        }
        self.last = Some(point);
    }

    pub fn display(&self) -> String {
        format!(
            "{} measured · First {} · Peak {} · Last {}",
            self.measured_buckets,
            Point::display(self.first),
            Point::display(self.peak),
            Point::display(self.last)
        )
    }
}

impl Point {
    pub(super) fn display(point: Option<Self>) -> String {
        point.map_or_else(
            || "Unavailable".into(),
            |point| format!("{} at +{} s", bytes(point.bytes), point.seconds),
        )
    }
}

fn stamp<S: Serializer>(time: &DateTime<FixedOffset>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&time.to_rfc3339_opts(SecondsFormat::AutoSi, false))
}

fn reading(value: Option<u64>) -> String {
    value.map_or_else(|| "Unavailable".into(), bytes)
}
