use super::{
    Change, Comparison, EvidencePair, Filter, Kind, Observation, ProcessIntervals, Scope,
    check_complete, complete_checks,
};
use crate::ssh::{TriageDelta, TriageReport, TriageSampleStatus, triage::Metric};
use serde::Serialize;
use std::{
    borrow::Cow,
    io::{self, BufWriter, Write},
};

impl Comparison {
    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        self.write_filtered_json(&Filter::default(), output)
    }

    pub fn write_filtered_json(&self, filter: &Filter, output: impl Write) -> io::Result<()> {
        let visible = self.matching_rows(filter);
        let changes = visible
            .iter()
            .map(|&index| {
                let change = &self.changes[index];
                let [before, after] = [0, 1].map(|side| self.change_side(change, side));
                let (disk, interface, cpu) = match (&change.kind, self.scope) {
                    (Kind::Named(reading), Scope::Disks) => (
                        Some(DiskDetails {
                            device: &reading.name,
                            metric: reading.metric,
                            comparable: reading.comparable,
                        }),
                        None,
                        None,
                    ),
                    (Kind::Named(reading), Scope::Interfaces) => (
                        None,
                        Some(InterfaceDetails {
                            name: &reading.name,
                            metric: reading.metric,
                            comparable: reading.comparable,
                        }),
                        None,
                    ),
                    (Kind::Named(reading), Scope::Cpus) => (
                        None,
                        None,
                        Some(CpuDetails {
                            id: super::named::cpu_id(&reading.name),
                            metric: reading.metric,
                            comparable: reading.comparable,
                        }),
                    ),
                    _ => (None, None, None),
                };
                let process = match &change.kind {
                    Kind::Process(reading) => Some(ProcessDetails {
                        command: &reading.command,
                        uid: reading.uid,
                        comparable: reading.comparable,
                    }),
                    _ => None,
                };
                ChangeReport {
                    probe_id: &self.reports[0].target.probes[change.probe].id,
                    changed: (self.scope == Scope::Overview).then_some(change.changed),
                    kind: match &change.kind {
                        Kind::Check => "check",
                        Kind::Finding(_) | Kind::Named(_) | Kind::Process(_) => "observation",
                    },
                    disk,
                    interface,
                    cpu,
                    process,
                    title: self.title(change),
                    before,
                    after,
                    delta: change.delta,
                }
            })
            .collect();
        let changed_checks = (0..self.reports[0].target.probes.len())
            .filter(|&probe| {
                visible
                    .iter()
                    .any(|&index| self.changes[index].probe == probe)
            })
            .map(|probe| CheckReport {
                id: &self.reports[0].target.probes[probe].id,
                before: check_side(&self.reports[0], probe),
                after: check_side(&self.reports[1], probe),
            })
            .collect();
        let [before, after] = [0, 1].map(|side| {
            let report = &self.reports[side];
            Source {
                file_name: self.file_name(side),
                started_unix_ms: report.collection.started_unix_ms,
                finished_unix_ms: report.collection.finished_unix_ms,
                complete_checks: complete_checks(report),
                total_checks: report.collection.samples.len(),
                stopped_by_user: report.collection.stopped_by_user,
                supervisor_status: report.collection.supervisor_status,
            }
        });
        let report = Report {
            schema_version: 1,
            scope: self.scope,
            filter: filter.is_active().then_some(filter),
            before,
            after,
            same_endpoint: self.same_endpoint(),
            changes,
            changed_checks,
        };
        let mut output = BufWriter::new(output);
        serde_json::to_writer(&mut output, &report).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }

    fn change_side(&self, change: &Change, side: usize) -> ChangeSide<'_> {
        let value = match &change.kind {
            Kind::Check => Some(Cow::Owned(self.value(change, side))),
            Kind::Finding(indices) => indices[side]
                .map(|index| Cow::Borrowed(self.reports[side].findings[index].value.as_str())),
            Kind::Named(reading) => reading.value(side).map(Cow::Owned),
            Kind::Process(reading) => reading.value(side).map(Cow::Owned),
        };
        let evidence = self
            .observation_line(change, side)
            .map(|(stdout_line, text)| Observation { stdout_line, text });
        let pid = match &change.kind {
            Kind::Process(reading) => reading.peaks[side].map(|peak| peak.pid),
            _ => None,
        };
        ChangeSide {
            value,
            evidence,
            evidence_pairs: self.observation_pairs(change, side),
            pid,
            intervals: self.process_intervals(change, side),
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    #[serde(skip_serializing_if = "Scope::is_summary")]
    scope: Scope,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<&'a Filter>,
    before: Source<'a>,
    after: Source<'a>,
    same_endpoint: bool,
    changes: Vec<ChangeReport<'a>>,
    changed_checks: Vec<CheckReport<'a>>,
}

#[derive(Serialize)]
struct Source<'a> {
    file_name: Option<Cow<'a, str>>,
    started_unix_ms: u64,
    finished_unix_ms: u64,
    complete_checks: usize,
    total_checks: usize,
    stopped_by_user: bool,
    supervisor_status: u32,
}

#[derive(Serialize)]
struct ChangeReport<'a> {
    probe_id: &'a str,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disk: Option<DiskDetails<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interface: Option<InterfaceDetails<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<CpuDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process: Option<ProcessDetails<'a>>,
    title: String,
    before: ChangeSide<'a>,
    after: ChangeSide<'a>,
    delta: Option<TriageDelta>,
}

#[derive(Serialize)]
struct DiskDetails<'a> {
    device: &'a str,
    metric: Metric,
    comparable: bool,
}

#[derive(Serialize)]
struct InterfaceDetails<'a> {
    name: &'a str,
    metric: Metric,
    comparable: bool,
}

#[derive(Serialize)]
struct CpuDetails {
    id: u32,
    metric: Metric,
    comparable: bool,
}

#[derive(Serialize)]
struct ProcessDetails<'a> {
    command: &'a str,
    uid: u32,
    comparable: bool,
}

#[derive(Serialize)]
struct ChangeSide<'a> {
    value: Option<Cow<'a, str>>,
    evidence: Option<Observation<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evidence_pairs: Vec<EvidencePair<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    intervals: Option<ProcessIntervals<'a>>,
}

#[derive(Serialize)]
struct CheckReport<'a> {
    id: &'a str,
    before: CheckSide<'a>,
    after: CheckSide<'a>,
}

#[derive(Serialize)]
struct CheckSide<'a> {
    status: TriageSampleStatus,
    exit_status: Option<u32>,
    complete: bool,
    command: &'a str,
    sampling: &'a str,
    stdout: Stream<'a>,
    stderr: Stream<'a>,
}

#[derive(Serialize)]
struct Stream<'a> {
    text: &'a str,
    at_byte_limit: bool,
}

fn check_side(report: &TriageReport, index: usize) -> CheckSide<'_> {
    let probe = &report.target.probes[index];
    let sample = &report.collection.samples[index];
    let [stdout, stderr] = [&sample.stdout, &sample.stderr].map(|output| Stream {
        text: &output.text,
        at_byte_limit: output.at_byte_limit,
    });
    CheckSide {
        status: sample.status,
        exit_status: sample.exit_status,
        complete: check_complete(report, index),
        command: &probe.command,
        sampling: &probe.sampling,
        stdout,
        stderr,
    }
}
