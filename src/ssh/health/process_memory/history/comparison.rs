use super::{
    History,
    summary::{GroupSeries, Point, Sample, Series, Summary},
};
use crate::{
    diagnostic_text::{markdown_literal, safe_text, ssh_endpoint},
    ssh::health::process_memory::comparison::{CgroupPath, Delta},
};
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

mod archive;
pub mod budget;
pub use archive::Archive;
pub(crate) use archive::{KIND as ARCHIVE_KIND, MAX_BYTES as ARCHIVE_MAX_BYTES};

pub struct Comparison {
    archive: Archive,
    same_endpoint: bool,
    pub same_recorded_identity: bool,
    pub metrics: [Metric; 3],
    pub cgroups: Vec<Group>,
}

#[derive(Serialize)]
struct Export<'a> {
    kind: &'static str,
    schema_version: u8,
    same_endpoint: bool,
    same_recorded_identity: bool,
    before: Summary<'a>,
    after: Summary<'a>,
    metrics: &'a [Metric],
    cgroups: &'a [Group],
}

#[derive(Serialize)]
pub struct Metric {
    pub id: &'static str,
    pub label: &'static str,
    pub series: SeriesComparison,
    #[serde(skip)]
    pub timeline_bytes: [Vec<Option<u64>>; 2],
}

#[derive(Serialize)]
pub struct Group {
    path: CgroupPath,
    present: [bool; 2],
    pub memory: SeriesComparison,
    pub swap: SeriesComparison,
}

#[derive(Serialize)]
pub struct SeriesComparison {
    measured_buckets: [usize; 2],
    first: Change,
    peak: Change,
    last: Change,
}

#[derive(Serialize)]
pub struct Change {
    before: Option<Point>,
    after: Option<Point>,
    delta: Option<Delta>,
}

impl Comparison {
    pub fn open([before, after]: [&Path; 2]) -> Result<Self> {
        Ok(Self::from_archive(Archive {
            names: [before, after].map(archive::source_name),
            histories: [
                History::open(before).context("Opening Before process memory history")?,
                History::open(after).context("Opening After process memory history")?,
            ],
        }))
    }

    pub fn open_archive(path: &Path) -> Result<Self> {
        Archive::open(path).map(Self::from_archive)
    }

    pub fn against_recording(before: &Path, recording: &History) -> Result<Self> {
        let baseline = History::open(before).context("Opening Before process memory history")?;
        Ok(Self::from_archive(Archive {
            names: [archive::source_name(before), "Current recording".to_owned()],
            histories: [baseline, recording.clone()],
        }))
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn names(&self) -> [&str; 2] {
        self.archive.names.each_ref().map(String::as_str)
    }

    pub fn from_archive(archive: Archive) -> Self {
        let [before, after] = archive.histories.each_ref().map(History::first_reading);
        let same_endpoint = before.endpoint() == after.endpoint();
        let same_recorded_identity = same_endpoint && before.identity() == after.identity();
        let [before, after] = archive.histories.each_ref().map(History::summary);
        let metrics = [
            Metric::new(
                "rss",
                "RSS",
                [&before, &after],
                [&before.resident, &after.resident],
                |sample| sample.rss_bytes,
            ),
            Metric::new(
                "pss",
                "PSS",
                [&before, &after],
                [&before.proportional, &after.proportional],
                |sample| sample.pss_bytes,
            ),
            Metric::new(
                "private-swap",
                "Private swap",
                [&before, &after],
                [&before.private_swap, &after.private_swap],
                |sample| sample.private_swap_bytes,
            ),
        ];
        let cgroups = Group::compare([&before.cgroups, &after.cgroups], same_endpoint);
        Self {
            archive,
            same_endpoint,
            same_recorded_identity,
            metrics,
            cgroups,
        }
    }

    pub fn histories(&self) -> [&History; 2] {
        self.archive.histories.each_ref()
    }

    /// Peak timestamps for RSS, PSS, and private swap on each displayed side.
    pub fn peak_sample_times(&self) -> [[Option<DateTime<FixedOffset>>; 3]; 2] {
        [
            self.metrics
                .each_ref()
                .map(|metric| metric.series.peak.before.map(|point| point.sampled_at)),
            self.metrics
                .each_ref()
                .map(|metric| metric.series.peak.after.map(|point| point.sampled_at)),
        ]
    }

    pub fn swap(&mut self) {
        self.archive.histories.swap(0, 1);
        self.archive.names.swap(0, 1);
        for metric in &mut self.metrics {
            metric.timeline_bytes.swap(0, 1);
            metric.series.swap();
        }
        for group in &mut self.cgroups {
            group.present.swap(0, 1);
            group.memory.swap();
            group.swap.swap();
        }
        if !self.same_endpoint {
            // Keep Before-only groups ahead of After-only groups in either direction.
            self.cgroups.sort_by_key(|group| !group.present[0]);
        }
    }

    pub fn write_json(&self, mut output: impl Write) -> io::Result<()> {
        let [before, after] = self.histories().map(History::summary);
        serde_json::to_writer_pretty(
            &mut output,
            &Export {
                kind: "w11term-ssh-process-memory-history-comparison",
                schema_version: 1,
                same_endpoint: self.same_endpoint,
                same_recorded_identity: self.same_recorded_identity,
                before,
                after,
                metrics: &self.metrics,
                cgroups: &self.cgroups,
            },
        )?;
        writeln!(output)?;
        output.flush()
    }

    pub fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "# SSH process memory history comparison\n")?;
        for ((side, name), history) in ["Before", "After"]
            .into_iter()
            .zip(self.names())
            .zip(self.histories())
        {
            let first = history.first_reading();
            let (host, user, port) = first.endpoint();
            let (pid, tick) = first.identity();
            let endpoint = markdown_literal(&safe_text(&ssh_endpoint(user, host, port)));
            let name = markdown_literal(&safe_text(name));
            let time = first
                .sampled_at
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z");
            writeln!(
                output,
                "- **{side}** {name} · {endpoint} · PID {pid} · Start tick {tick} · First reading {time} · {}",
                history.coverage_label()
            )?;
        }
        if !self.same_recorded_identity {
            writeln!(
                output,
                "\nThe recorded SSH endpoints or process identities differ."
            )?;
        }
        writeln!(
            output,
            "\nOffsets are relative to each recording’s start. Changes use the measured readings.\n"
        )?;
        for metric in &self.metrics {
            writeln!(output, "## {}\n", metric.label)?;
            metric.series.write_markdown(&mut output)?;
        }
        for group in &self.cgroups {
            let path = markdown_literal(group.path_label());
            writeln!(
                output,
                "## Cgroup {path}{}\n",
                group
                    .side_label()
                    .map_or_else(String::new, |side| format!(" · {side}"))
            )?;
            writeln!(output, "### Memory\n")?;
            group.memory.write_markdown(&mut output)?;
            writeln!(output, "### Swap\n")?;
            group.swap.write_markdown(&mut output)?;
        }
        output.flush()
    }
}

impl Metric {
    fn new(
        id: &'static str,
        label: &'static str,
        histories: [&Summary<'_>; 2],
        series: [&Series; 2],
        value: fn(&Sample) -> Option<u64>,
    ) -> Self {
        Self {
            id,
            label,
            series: SeriesComparison::new(series.map(Some)),
            timeline_bytes: histories.map(|history| {
                history
                    .buckets
                    .iter()
                    .map(|sample| sample.as_ref().and_then(value))
                    .collect()
            }),
        }
    }
}

impl Group {
    fn compare(sides: [&[GroupSeries]; 2], same_endpoint: bool) -> Vec<Self> {
        let mut groups = BTreeMap::<_, [Option<&GroupSeries>; 2]>::new();
        for (side, groups_on_side) in sides.into_iter().enumerate() {
            let endpoint_key = if same_endpoint { 0 } else { side };
            for group in groups_on_side {
                groups
                    .entry((endpoint_key, &group.path.base64))
                    .or_default()[side] = Some(group);
            }
        }
        groups
            .into_values()
            .filter_map(|pair| {
                Some(Self {
                    path: pair.iter().flatten().next()?.path.clone(),
                    present: pair.map(|group| group.is_some()),
                    memory: SeriesComparison::new(
                        pair.map(|group| group.map(|group| &group.memory)),
                    ),
                    swap: SeriesComparison::new(pair.map(|group| group.map(|group| &group.swap))),
                })
            })
            .collect()
    }

    pub fn path_label(&self) -> &str {
        &self.path.text
    }

    pub fn side_label(&self) -> Option<&'static str> {
        match self.present {
            [true, false] => Some("Before only"),
            [false, true] => Some("After only"),
            _ => None,
        }
    }
}

impl SeriesComparison {
    fn new(series: [Option<&Series>; 2]) -> Self {
        Self {
            measured_buckets: series.map(|side| side.map_or(0, |series| series.measured_buckets)),
            first: Change::new(series.map(|side| side?.first)),
            peak: Change::new(series.map(|side| side?.peak)),
            last: Change::new(series.map(|side| side?.last)),
        }
    }

    fn swap(&mut self) {
        self.measured_buckets.swap(0, 1);
        self.first = Change::new([self.first.after, self.first.before]);
        self.peak = Change::new([self.peak.after, self.peak.before]);
        self.last = Change::new([self.last.after, self.last.before]);
    }

    pub fn coverage(&self) -> String {
        let [before, after] = self.measured_buckets;
        format!("Measured samples · Before {before} · After {after}")
    }

    pub fn readings(&self) -> [(&'static str, &Change); 3] {
        [
            ("First", &self.first),
            ("Peak", &self.peak),
            ("Last", &self.last),
        ]
    }

    fn write_markdown(&self, output: &mut impl Write) -> io::Result<()> {
        writeln!(output, "{}\n", self.coverage())?;
        for (name, change) in self.readings() {
            writeln!(output, "- **{name}** · {}", change.display())?;
        }
        writeln!(output)
    }
}

impl Change {
    fn new(points @ [before, after]: [Option<Point>; 2]) -> Self {
        Self {
            before,
            after,
            delta: Delta::bytes(points.map(|point| point.map(|point| point.bytes)), true),
        }
    }

    pub fn display(&self) -> String {
        let mut result = format!(
            "Before {} · After {}",
            Point::display(self.before),
            Point::display(self.after)
        );
        if let Some(delta) = &self.delta {
            result.push_str(&format!(" · Change {}", delta.display()));
        }
        result
    }
}
