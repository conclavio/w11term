//! Shared offline comparison of saved Linux triage reports.

use crate::{
    diagnostic_text::escape_display,
    ssh::{TriageDelta, TriageFinding, TriageReport, TriageSampleStatus},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

mod archive;
pub use archive::BundlePosition;
mod budget_settings;
mod budgets;
pub use budgets::{Budget, BudgetMetric, ProcessTarget, VerdictRow};
mod columns;
pub use columns::{ColumnChange, ColumnComparison};
mod export;
mod filter;
pub use filter::Filter;
pub mod hosts;
mod intervals;
pub use intervals::{
    FindingTimeline, IntervalExtremes, IntervalPair, Intervals, MetricFormat, MetricInterval,
    MetricIntervals, ResourcePeak, ResourceReading, ResourceTable,
};
mod json;
mod named;
mod processes;
pub use processes::{ProcessInterval, ProcessIntervals};
mod time;
pub use time::{
    JournalPair, compact_local_window, journal_window, local_observation_time, local_sample_output,
    local_window, pidstat_clock_for_cpu,
};

pub const SIDES: [&str; 2] = ["Before", "After"];

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Summary,
    Overview,
    Disks,
    Interfaces,
    Cpus,
    Processes,
}

impl Scope {
    pub const CHOICES: [(&'static str, Self); 6] = [
        ("Summary changes", Self::Summary),
        ("All checks and findings", Self::Overview),
        ("Disk devices", Self::Disks),
        ("Network interfaces", Self::Interfaces),
        ("Logical CPUs", Self::Cpus),
        ("Processes", Self::Processes),
    ];

    pub fn list_label(self) -> &'static str {
        match self {
            Self::Summary => "Triage report changes",
            Self::Overview => "Triage checks and findings",
            Self::Disks => "Disk measurements",
            Self::Interfaces => "Interface measurements",
            Self::Cpus => "Logical CPU measurements",
            Self::Processes => "Process CPU measurements",
        }
    }

    pub fn empty_message(self) -> &'static str {
        match self {
            Self::Summary => "No changes in check coverage or reported observations.",
            Self::Overview => "No checks or findings in these reports.",
            Self::Disks => "No iostat device measurements were recognized.",
            Self::Interfaces => "No sar interface measurements were recognized.",
            Self::Cpus => "No mpstat logical CPU measurements were recognized.",
            Self::Processes => "No pidstat process CPU measurements were recognized.",
        }
    }

    fn is_summary(&self) -> bool {
        *self == Self::Summary
    }

    pub fn includes_checks(self) -> bool {
        matches!(self, Self::Summary | Self::Overview)
    }
}

enum Kind {
    Check,
    Finding([Option<usize>; 2]),
    Named(named::NamedChange),
    Process(processes::ProcessChange),
}

pub struct Change {
    pub probe: usize,
    kind: Kind,
    pub delta: Option<TriageDelta>,
    /// Whether this row survives the Changes only filter.
    pub changed: bool,
}

#[derive(Serialize)]
pub struct Observation<'a> {
    pub stdout_line: usize,
    pub text: &'a str,
}

/// Two readings of the same counter within one side of the comparison.
#[derive(Serialize)]
pub struct EvidencePair<'a> {
    pub first: Observation<'a>,
    pub second: Observation<'a>,
}

impl Change {
    /// Match the same check or observations after reversing their report roles.
    pub fn matches_swapped(&self, original: &Self) -> bool {
        self.probe == original.probe
            && match (&self.kind, &original.kind) {
                (Kind::Check, Kind::Check) => true,
                (Kind::Finding(new), Kind::Finding([before, after])) => new == &[*after, *before],
                (Kind::Named(new), Kind::Named(old)) => {
                    new.name == old.name && new.metric == old.metric
                }
                (Kind::Process(new), Kind::Process(old)) => {
                    new.uid == old.uid && new.command == old.command
                }
                _ => false,
            }
    }
}

/// Index each immutable stdout stream on its first evidence lookup. Exports
/// request peaks in measurement order, often far from their capture order.
#[derive(Default)]
struct LineIndex {
    starts: OnceLock<Vec<usize>>,
    intervals: OnceLock<crate::ssh::triage::IntervalIndex>,
}

impl LineIndex {
    fn get<'a>(&self, text: &'a str, line: usize) -> Option<&'a str> {
        let row = line.checked_sub(1)?;
        let starts = self.starts.get_or_init(|| {
            let mut starts = Vec::new();
            let mut offset = 0;
            for row in text.split_inclusive('\n') {
                starts.push(offset);
                offset += row.len();
            }
            starts
        });
        let start = *starts.get(row)?;
        let end = starts.get(line).copied().unwrap_or(text.len());
        text.get(start..end).map(str::trim)
    }
}

pub struct Comparison {
    reports: [Arc<TriageReport>; 2],
    stdout_lines: Vec<[LineIndex; 2]>,
    paths: [Option<PathBuf>; 2],
    archive_names: [Option<String>; 2],
    bundle_position: Option<BundlePosition>,
    scope: Scope,
    changes: Vec<Change>,
}

impl Comparison {
    pub fn new(reports: [Arc<TriageReport>; 2], paths: [Option<PathBuf>; 2]) -> Self {
        Self::build(reports, paths, Scope::Summary)
    }

    fn build(reports: [Arc<TriageReport>; 2], paths: [Option<PathBuf>; 2], scope: Scope) -> Self {
        let [before, after] = &reports;
        let same_target = before.target.same_endpoint(&after.target);
        let stdout_lines = (0..before.target.probes.len())
            .map(|_| Default::default())
            .collect();
        if !scope.includes_checks() {
            let changes = if scope == Scope::Processes {
                processes::changes([before, after], same_target)
            } else {
                named::changes([before, after], same_target, scope)
            };
            return Self {
                reports,
                stdout_lines,
                paths,
                archive_names: [None, None],
                bundle_position: None,
                scope,
                changes,
            };
        }
        let mut changes = Vec::new();
        for probe in 0..before.target.probes.len() {
            let changed = !same_recipe([before, after], probe)
                || check_status(before, probe) != check_status(after, probe);
            if changed || scope == Scope::Overview {
                changes.push(Change {
                    probe,
                    kind: Kind::Check,
                    delta: None,
                    changed,
                });
            }
        }
        for (index, first) in before.findings.iter().enumerate() {
            let peer = after
                .findings
                .iter()
                .position(|second| same_finding(first, second));
            let Some(probe) = probe_for(before, first) else {
                continue;
            };
            let second = peer.map(|id| &after.findings[id]);
            let delta = second
                .filter(|_| {
                    same_recipe([before, after], probe)
                        && [before, after]
                            .into_iter()
                            .all(|report| check_complete(report, probe))
                })
                .and_then(|finding| finding.delta_from(first, same_target));
            let changed =
                second.is_none_or(|second| first.value != second.value) || delta.is_some();
            if changed || scope == Scope::Overview {
                changes.push(Change {
                    probe,
                    kind: Kind::Finding([Some(index), peer]),
                    delta,
                    changed,
                });
            }
        }
        for (index, second) in after.findings.iter().enumerate() {
            if !before
                .findings
                .iter()
                .any(|first| same_finding(first, second))
                && let Some(probe) = probe_for(after, second)
            {
                changes.push(Change {
                    probe,
                    kind: Kind::Finding([None, Some(index)]),
                    delta: None,
                    changed: true,
                });
            }
        }
        if scope == Scope::Overview {
            // Keep every Summary index stable across the two views. Follow the
            // changes with matching findings, then matching check statuses.
            changes.sort_by_key(|row| match (row.changed, &row.kind) {
                (true, _) => 0,
                (false, Kind::Check) => 2,
                _ => 1,
            });
        }
        Self {
            reports,
            stdout_lines,
            paths,
            archive_names: [None, None],
            bundle_position: None,
            scope,
            changes,
        }
    }

    pub fn reports(&self) -> &[Arc<TriageReport>; 2] {
        &self.reports
    }

    pub fn swapped(&self) -> Self {
        let [before, after] = &self.reports;
        let [before_path, after_path] = &self.paths;
        let mut comparison = Self::build(
            [after.clone(), before.clone()],
            [after_path.clone(), before_path.clone()],
            self.scope,
        );
        comparison.archive_names = [self.archive_names[1].clone(), self.archive_names[0].clone()];
        comparison
    }

    pub fn with_scope(&self, scope: Scope) -> Self {
        let mut comparison = Self::build(self.reports.clone(), self.paths.clone(), scope);
        comparison.archive_names = self.archive_names.clone();
        comparison.bundle_position = self.position_in(&comparison);
        comparison
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn same_endpoint(&self) -> bool {
        self.reports[0]
            .target
            .same_endpoint(&self.reports[1].target)
    }

    pub fn after_path(&self) -> Option<&Path> {
        self.paths[1].as_deref()
    }

    pub fn before_source(&self) -> (Arc<TriageReport>, Option<PathBuf>) {
        (self.reports[0].clone(), self.paths[0].clone())
    }

    pub fn value(&self, change: &Change, side: usize) -> String {
        let report = &self.reports[side];
        match &change.kind {
            Kind::Check => check_status(report, change.probe),
            Kind::Finding(indices) => indices[side].map_or_else(
                || "Observation unavailable".into(),
                |index| display_output(&report.findings[index].value),
            ),
            Kind::Named(reading) => reading
                .value(side)
                .unwrap_or_else(|| "Observation unavailable".into()),
            Kind::Process(reading) => reading
                .value(side)
                .unwrap_or_else(|| "Observation unavailable".into()),
        }
    }

    /// A single follow-up carries the measurement, never the resource name,
    /// command, user, PID, raw output or local filename.
    pub fn change_measurement(&self, change: &Change) -> String {
        let probe = &self.reports[0].target.probes[change.probe].id;
        let label = match &change.kind {
            Kind::Named(reading) => reading.metric.label().to_owned(),
            Kind::Process(_) => crate::ssh::triage::Metric::ProcessCpu.label().to_owned(),
            Kind::Finding(_) | Kind::Check => self.title(change),
        };
        let [before, after] = self
            .reports
            .each_ref()
            .map(|report| check_status(report, change.probe));
        if matches!(change.kind, Kind::Check) {
            return format!("{label} · Before {before} · After {after}");
        }
        let value = |side: usize| match &change.kind {
            Kind::Process(reading) => reading.peaks[side].map_or_else(
                || "Observation unavailable".to_owned(),
                |peak| format!("{:.1}%", peak.cpu),
            ),
            Kind::Finding(indices) => indices[side].map_or_else(
                || "Observation unavailable".to_owned(),
                |index| self.reports[side].findings[index].anonymous_value(),
            ),
            Kind::Named(_) | Kind::Check => self.value(change, side),
        };
        let delta = change
            .delta
            .map_or_else(String::new, |value| format!(" · {value}"));
        let sampling = if same_recipe(self.reports.each_ref().map(Arc::as_ref), change.probe) {
            "Same sampling"
        } else {
            "Sampling changed"
        };
        format!(
            "{probe} · {label} · Before {} ({before}) · After {} ({after}){delta} · {sampling}",
            value(0),
            value(1)
        )
    }

    pub fn title(&self, change: &Change) -> String {
        let probe = &self.reports[0].target.probes[change.probe];
        match &change.kind {
            Kind::Check if !same_recipe(self.reports.each_ref().map(Arc::as_ref), change.probe) => {
                format!("{} check or sampling changed", probe.id)
            }
            Kind::Check => format!("{} check status", probe.id),
            Kind::Finding(indices) => self
                .reports
                .iter()
                .zip(indices)
                .find_map(|(report, index)| index.map(|index| &report.findings[index]))
                .map_or_else(|| probe.id.clone(), |finding| finding.label.clone()),
            Kind::Named(reading) if self.scope == Scope::Cpus => {
                format!(
                    "CPU {} · {}",
                    named::cpu_id(&reading.name),
                    reading.metric.label()
                )
            }
            Kind::Named(reading) => {
                format!(
                    "{} · {}",
                    display_output(&reading.name),
                    reading.metric.label()
                )
            }
            Kind::Process(reading) => format!(
                "{} · UID {} · {}",
                display_output(&reading.command),
                reading.uid,
                crate::ssh::triage::Metric::ProcessCpu.label()
            ),
        }
    }

    pub fn source_name(&self, side: usize) -> Cow<'_, str> {
        self.file_name(side)
            .unwrap_or(Cow::Borrowed("Current collection"))
    }

    fn file_name(&self, side: usize) -> Option<Cow<'_, str>> {
        self.archive_names[side]
            .as_deref()
            .map(Cow::Borrowed)
            .or_else(|| {
                self.paths[side]
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy())
            })
    }

    fn stdout_line(&self, probe: usize, side: usize, line: usize) -> Option<&str> {
        let text = &self.reports[side].collection.samples[probe].stdout.text;
        self.stdout_lines[probe][side].get(text, line)
    }

    pub fn observation_metric(
        &self,
        change: &Change,
        side: usize,
    ) -> Option<crate::ssh::TriageMetric> {
        match &change.kind {
            Kind::Check => None,
            Kind::Finding(indices) => self.reports[side].findings[indices[side]?].metric(),
            Kind::Named(reading) => Some(reading.metric),
            Kind::Process(_) => Some(crate::ssh::TriageMetric::ProcessCpu),
        }
    }

    pub fn observation_line(&self, change: &Change, side: usize) -> Option<(usize, &str)> {
        let report = &self.reports[side];
        let line = match &change.kind {
            Kind::Check => return None,
            Kind::Finding(indices) => report.findings[indices[side]?].stdout_line?,
            Kind::Named(reading) => reading.line(side)?,
            Kind::Process(reading) => reading.peaks[side]?.line,
        };
        Some((line, self.stdout_line(change.probe, side, line)?))
    }

    /// Keep the single-line API and JSON field stable. The kernel parsers
    /// match counters by identity, even when the second table changes order.
    pub fn observation_pairs(&self, change: &Change, side: usize) -> Vec<EvidencePair<'_>> {
        let Kind::Finding(indices) = &change.kind else {
            return Vec::new();
        };
        let Some(index) = indices[side] else {
            return Vec::new();
        };
        let row = |stdout_line| {
            Some(Observation {
                stdout_line,
                text: self.stdout_line(change.probe, side, stdout_line)?,
            })
        };
        self.reports[side].findings[index]
            .evidence_pairs()
            .iter()
            .filter_map(|&[first, second]| {
                Some(EvidencePair {
                    first: row(first)?,
                    second: row(second)?,
                })
            })
            .collect()
    }
}

fn probe_for(report: &TriageReport, finding: &TriageFinding) -> Option<usize> {
    report
        .target
        .probes
        .iter()
        .position(|probe| probe.id == finding.sample_id)
}

fn same_finding(left: &TriageFinding, right: &TriageFinding) -> bool {
    left.resource == right.resource
        && left.sample_id == right.sample_id
        && left.label == right.label
}

fn same_recipe(reports: [&TriageReport; 2], probe: usize) -> bool {
    let [before, after] = reports.map(|report| &report.target.probes[probe]);
    before.command == after.command && before.sampling == after.sampling
}

fn comparable_probe(reports: [&TriageReport; 2], probe: usize, same_endpoint: bool) -> bool {
    probe_comparison_issue(reports, probe, same_endpoint).is_none()
}

fn probe_comparison_issue(
    reports: [&TriageReport; 2],
    probe: usize,
    same_endpoint: bool,
) -> Option<&'static str> {
    if !same_endpoint {
        Some("Different SSH targets")
    } else if !same_recipe(reports, probe) {
        Some("Different sampling settings")
    } else if reports.iter().any(|report| {
        !check_complete(report, probe) || report.collection.samples[probe].exit_status != Some(0)
    }) {
        Some("Incomplete probe")
    } else {
        None
    }
}

pub fn check_complete(report: &TriageReport, probe: usize) -> bool {
    let sample = &report.collection.samples[probe];
    sample.status == TriageSampleStatus::Ok
        && !sample.stdout.at_byte_limit
        && !sample.stderr.at_byte_limit
}

fn complete_checks(report: &TriageReport) -> usize {
    (0..report.collection.samples.len())
        .filter(|&index| check_complete(report, index))
        .count()
}

pub fn coverage_summary(report: &TriageReport) -> String {
    let count = report.collection.samples.len();
    let complete = complete_checks(report);
    let mut summary = format!("{complete} of {count} checks complete");
    let fallbacks = report
        .collection
        .samples
        .iter()
        .filter(|sample| sample.fallback_source().is_some())
        .count();
    if fallbacks != 0 {
        summary.push_str(&format!(" · {fallbacks} with /proc data"));
    }
    if report.collection.stopped_by_user {
        summary.push_str(" · Stopped by request");
    } else if report.collection.supervisor_status != 0 {
        summary.push_str(&format!(
            " · Collector exit {}",
            report.collection.supervisor_status
        ));
    }
    summary
}

pub fn check_status(report: &TriageReport, probe: usize) -> String {
    let sample = &report.collection.samples[probe];
    let mut status = status_label(sample.status).to_owned();
    if let Some(source) = sample.fallback_source() {
        status.push_str(&format!(" · {source} fallback"));
    }
    if let Some(exit) = sample.exit_status {
        status.push_str(&format!(" · Exit {exit}"));
    }
    for (label, limited) in [
        ("output", sample.stdout.at_byte_limit),
        ("standard error", sample.stderr.at_byte_limit),
    ] {
        if limited {
            status.push_str(&format!(" · {label} byte limit"));
        }
    }
    status
}

pub fn status_label(status: TriageSampleStatus) -> &'static str {
    match status {
        TriageSampleStatus::Ok => "OK",
        TriageSampleStatus::Missing => "Utility missing",
        TriageSampleStatus::TimedOut => "Timed out",
        TriageSampleStatus::Incomplete => "Incomplete",
        TriageSampleStatus::OutputLimit => "Output limit",
        TriageSampleStatus::PermissionDenied => "Permission denied",
        TriageSampleStatus::Failed => "Failed",
    }
}

pub fn display_output(text: &str) -> String {
    escape_display(text, |c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

fn markdown_cell(text: &str) -> String {
    crate::diagnostic_text::approval_text(&text.replace('\\', "\\\\")).replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_evidence_matches_trimmed_physical_lines_in_any_order() {
        for text in ["", "\n", "\r\n\n", " β\t \r\n\n\tπ\n", " σ\rδ\n\tlast "] {
            let lines = LineIndex::default();
            let expected: Vec<_> = text.lines().map(str::trim).collect();
            assert_eq!(lines.get(text, 0), None);
            for i in (0..expected.len()).rev().chain(0..expected.len()) {
                assert_eq!(lines.get(text, i + 1), Some(expected[i]));
            }
            assert_eq!(lines.get(text, expected.len() + 1), None);
        }
    }

    #[test]
    fn comparison_output_keeps_physical_lines_and_tabs() {
        assert_eq!(
            display_output("first\trow\r\nsecond\u{2028}third\u{2029}fourth\n\u{202e}\x1b"),
            "first\trow\r\nsecond\\u{2028}third\\u{2029}fourth\n\\u{202e}\\u{1b}"
        );
    }
}
