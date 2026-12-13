use super::{Alignment, Comparison, Kind, Row, Scope, TimeWindow, TimingAnchor, TimingThresholds};
use crate::syscall_trace::{
    CaptureCoverage, CapturePresetMismatch, MAX_QUERY_CHARS, MergeOrder, Outcome, SourceCapture,
    Trace, duration_delta_ms,
};
use crate::transcript::BoundedWriter;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use std::{
    borrow::Cow,
    fs::{self, File},
    io::{self, BufReader, Read, Write},
    num::NonZeroU32,
    os::windows::io::AsRawHandle,
    path::{self, Component, Path, Prefix},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{FILE_TYPE_DISK, GetFileType},
};

const SCHEMA_VERSION: u8 = 1;
const MAX_REPORT_BYTES: u64 = 256 * 1024 * 1024;
const REPORT_TOO_LARGE: &str = "Syscall comparison report exceeds 256 MiB";
const REPORT_NOT_FILE: &str = "Choose a regular file for the syscall comparison report";

/// Applied comparison options that can be carried forward to a new pair of traces.
pub struct Options {
    pub filter: String,
    pub scope: Scope,
    pub timing: TimingThresholds,
    pub anchor: Option<[(usize, u32); 2]>,
}

impl Options {
    pub fn open_report(path: &Path) -> Result<Self> {
        let absolute = path::absolute(path)
            .with_context(|| format!("Resolving comparison report {}", path.display()))?;
        ensure!(report_file_namespace(&absolute), REPORT_NOT_FILE);
        let metadata = fs::metadata(&absolute)
            .with_context(|| format!("Reading comparison report metadata {}", path.display()))?;
        ensure!(metadata.is_file(), REPORT_NOT_FILE);
        ensure!(metadata.len() <= MAX_REPORT_BYTES, REPORT_TOO_LARGE);
        // Validate the opened object as well, since the chosen file may have changed.
        let file = File::open(absolute)
            .with_context(|| format!("Opening comparison report {}", path.display()))?;
        let file_type = unsafe { GetFileType(HANDLE(file.as_raw_handle())) };
        ensure!(file_type == FILE_TYPE_DISK, REPORT_NOT_FILE);
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), REPORT_NOT_FILE);
        ensure!(metadata.len() <= MAX_REPORT_BYTES, REPORT_TOO_LARGE);
        Self::read_report(file)
    }

    /// Read only the options. Source names, change rows and prior check results are ignored.
    pub fn read_report(input: impl Read) -> Result<Self> {
        Self::read_report_with_limit(input, MAX_REPORT_BYTES)
    }

    fn read_report_with_limit(input: impl Read, limit: u64) -> Result<Self> {
        let mut input = BufReader::new(input.take(limit + 1));
        let report = serde_json::from_reader(&mut input);
        // Reserve one byte to tell an exact-length file from a truncated prefix.
        ensure!(input.get_ref().limit() != 0, REPORT_TOO_LARGE);
        let report: SavedOptions = report.context("Reading syscall comparison JSON options")?;
        ensure!(
            report.schema_version == SCHEMA_VERSION,
            "Unsupported syscall comparison report schema version {}",
            report.schema_version
        );
        ensure!(
            report.filter.chars().count() <= MAX_QUERY_CHARS,
            "The report's comparison filter exceeds {MAX_QUERY_CHARS} characters"
        );
        ensure!(
            report
                .time_window
                .is_none_or(TimeWindow::valid_report_window),
            "Invalid time window bounds in the syscall comparison report"
        );
        let timing = report.timing_thresholds.unwrap_or_default();
        ensure!(
            timing.valid_report_thresholds(),
            "The report's relative timing threshold must be from 0 to 100"
        );
        let anchor = report
            .timing_anchor
            .map(|anchor| {
                let positions = [anchor.working, anchor.failing];
                ensure!(
                    positions
                        .iter()
                        .all(|position| position.file_number != 0 && position.line != 0),
                    "The report's timing reference requires one-based file and line positions"
                );
                Ok(positions.map(|position| (position.file_number, position.line)))
            })
            .transpose()?;
        let scope = Scope::new(report.include_timing, report.change_kind)
            .with_alignment(report.alignment_filter)
            .with_time_window(report.time_window)
            .with_pids([report.working_pid_filter, report.failing_pid_filter]);
        Ok(Self {
            filter: report.filter,
            scope,
            timing,
            anchor,
        })
    }
}

fn report_file_namespace(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
        Prefix::UNC(_, share) | Prefix::VerbatimUNC(_, share) => {
            !share.eq_ignore_ascii_case("pipe")
                && !share.eq_ignore_ascii_case("mailslot")
                && !share.eq_ignore_ascii_case("IPC$")
        }
        Prefix::Verbatim(name) => name.to_str().is_some_and(|name| {
            name.get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Volume{"))
                && name
                    .get(7..)
                    .and_then(|guid| guid.strip_suffix('}'))
                    .is_some_and(|guid| {
                        guid.len() == 36 && guid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                    })
        }),
        Prefix::DeviceNS(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_options_read_at_most_one_byte_past_the_report_limit() -> Result<()> {
        struct Counted<'a, R> {
            input: R,
            bytes: &'a mut usize,
        }
        impl<R: Read> Read for Counted<'_, R> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let length = self.input.read(buf)?;
                *self.bytes += length;
                Ok(length)
            }
        }
        let report = br#"{"schema_version":1,"filter":"openat","include_timing":true,"changes":[{"description":"discarded"}]}"#;
        let limit = report.len() as u64 + 8;
        let padded = |padding| report.as_slice().chain(io::repeat(b' ').take(padding));
        let options = Options::read_report_with_limit(padded(8), limit)?;
        assert_eq!(options.filter, "openat");
        assert!(options.scope.include_timing());

        let mut bytes = 0;
        let input = Counted {
            input: padded(32_768),
            bytes: &mut bytes,
        };
        let Err(error) = Options::read_report_with_limit(input, limit) else {
            panic!("expected an oversized report to be rejected");
        };
        assert_eq!(error.to_string(), REPORT_TOO_LARGE);
        assert_eq!(bytes as u64, limit + 1);

        let Err(error) =
            Options::read_report_with_limit(report.as_slice(), report.len() as u64 - 2)
        else {
            panic!("expected a truncated JSON prefix at the byte limit to be rejected");
        };
        assert_eq!(error.to_string(), REPORT_TOO_LARGE);
        Ok(())
    }

    #[test]
    fn comparison_reports_distinguish_file_and_device_namespaces() {
        for file in [
            r"C:\reports\comparison.json",
            r"\\?\C:\reports\comparison.json",
            r"\\server\reports\comparison.json",
            r"\\?\UNC\server\reports\comparison.json",
            r"\\?\Volume{00000000-1111-2222-3333-444444444444}\comparison.json",
        ] {
            assert!(report_file_namespace(Path::new(file)), "{file}");
        }
        for device in [
            r"\\.\pipe\report",
            r"\\server\PIPE\report",
            r"\\?\UNC\server\mailslot\report",
            r"\\?\GLOBALROOT\Device\report",
        ] {
            assert!(!report_file_namespace(Path::new(device)), "{device}");
        }
    }
}

#[derive(Deserialize)]
struct SavedOptions {
    schema_version: u8,
    filter: String,
    include_timing: bool,
    change_kind: Option<Kind>,
    alignment_filter: Option<Alignment>,
    time_window: Option<TimeWindow>,
    working_pid_filter: Option<NonZeroU32>,
    failing_pid_filter: Option<NonZeroU32>,
    timing_thresholds: Option<TimingThresholds>,
    timing_anchor: Option<SavedAnchor>,
    #[serde(rename = "changes")]
    _changes: serde::de::IgnoredAny,
}

#[derive(Deserialize)]
struct SavedAnchor {
    working: SavedPosition,
    failing: SavedPosition,
}

#[derive(Deserialize)]
struct SavedPosition {
    file_number: usize,
    line: u32,
}

impl Comparison {
    /// Write a versioned report of the visible changes with the same matching evidence as the viewer.
    pub fn write_json(
        &self,
        query: &str,
        include_timing: bool,
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<()> {
        self.write_scoped_json(query, Scope::new(include_timing, None), anchor, output)
    }

    pub fn write_scoped_json(
        &self,
        query: &str,
        scope: Scope,
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<()> {
        self.validate_pids(scope.pids()).map_err(io::Error::other)?;
        let filter = report_filter(query);
        let (rows, unplaced) = self.matching_evidence(filter, scope, anchor);
        self.write_report(
            filter,
            scope,
            &rows,
            anchor,
            (CaptureCoverage::new(&self.traces), None, unplaced.len()),
            output,
        )
    }

    /// Check the same changes as the JSON report and preserve evidence for every outcome.
    pub fn write_json_with_change_check(
        &self,
        query: &str,
        include_timing: bool,
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<ChangeCheckStatus> {
        self.write_scoped_change_check(query, Scope::new(include_timing, None), anchor, output)
    }

    pub fn write_scoped_change_check(
        &self,
        query: &str,
        scope: Scope,
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<ChangeCheckStatus> {
        self.validate_pids(scope.pids()).map_err(io::Error::other)?;
        let filter = report_filter(query);
        let (mut rows, unplaced) =
            self.matching_evidence(filter, scope.with_alignment(None), anchor);
        let mut excluded_uncertain_changes = 0;
        rows.retain(|&(index, _)| {
            let uncertain = self.rows[index].uncertain;
            let keep = scope.matches_alignment(uncertain);
            if uncertain && !keep {
                excluded_uncertain_changes += 1;
            }
            keep
        });
        let uncertain_changes = rows
            .iter()
            .filter(|&&(index, _)| self.rows[index].uncertain)
            .count();
        let confirmed_changes = rows.len() - uncertain_changes;
        let unplaced_time_changes = unplaced
            .into_iter()
            .filter(|&index| {
                self.row_in_scope(index, scope) || scope.alignment() == Some(Alignment::Reliable)
            })
            .count();
        let [working_incomplete_records, failing_incomplete_records] =
            self.traces.each_ref().map(|trace| trace.incomplete);
        let coverage = CaptureCoverage::new(&self.traces);
        let capture_inconclusive = coverage.inconclusive();
        let status = if confirmed_changes != 0 && !capture_inconclusive {
            ChangeCheckStatus::Changed
        } else if self.limited_for(scope.includes(Kind::Timing))
            || uncertain_changes != 0
            || excluded_uncertain_changes != 0
            || unplaced_time_changes != 0
            || working_incomplete_records != 0
            || failing_incomplete_records != 0
            || capture_inconclusive
        {
            ChangeCheckStatus::Inconclusive
        } else {
            ChangeCheckStatus::Unchanged
        };
        let check = ChangeCheck {
            status,
            confirmed_changes,
            uncertain_changes,
            excluded_uncertain_changes: (excluded_uncertain_changes > 0)
                .then_some(excluded_uncertain_changes),
            working_incomplete_records,
            failing_incomplete_records,
        };
        self.write_report(
            filter,
            scope,
            &rows,
            anchor,
            (coverage, Some(check), unplaced_time_changes),
            output,
        )?;
        Ok(status)
    }

    fn matching_evidence(
        &self,
        filter: &str,
        scope: Scope,
        anchor: Option<TimingAnchor>,
    ) -> (Vec<(usize, usize)>, Vec<usize>) {
        let matches = self.search_evidence(filter, scope, anchor);
        let rows = matches
            .matches
            .into_iter()
            .map(|matched| {
                let row = &self.rows[matched.index];
                (matched.index, matched.sample.unwrap_or(row.sample))
            })
            .collect();
        (rows, matches.unplaced)
    }

    /// Write a report from the viewer's ordered (row index, evidence index) selection.
    pub fn write_visible_json(
        &self,
        filter: &str,
        include_timing: bool,
        rows: &[(usize, usize)],
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<()> {
        self.write_visible_scoped_json(
            filter,
            Scope::new(include_timing, None),
            rows,
            anchor,
            output,
        )
    }

    pub fn write_visible_scoped_json(
        &self,
        filter: &str,
        scope: Scope,
        rows: &[(usize, usize)],
        anchor: Option<TimingAnchor>,
        output: impl Write,
    ) -> io::Result<()> {
        self.validate_pids(scope.pids()).map_err(io::Error::other)?;
        let unplaced = scope.time_window().map_or(0, |_| {
            self.search_evidence(report_filter(filter), scope, anchor)
                .unplaced
                .len()
        });
        self.write_report(
            filter,
            scope,
            rows,
            anchor,
            (CaptureCoverage::new(&self.traces), None, unplaced),
            output,
        )
    }

    fn write_report(
        &self,
        filter: &str,
        scope: Scope,
        rows: &[(usize, usize)],
        anchor: Option<TimingAnchor>,
        (coverage, change_check, unplaced_time_changes): (
            CaptureCoverage,
            Option<ChangeCheck>,
            usize,
        ),
        output: impl Write,
    ) -> io::Result<()> {
        if rows.iter().any(|&(index, sample)| {
            !self.row_in_scope(index, scope)
                || sample >= self.rows[index].evidence_count()
                || scope.time_window().is_some_and(|window| {
                    !self.evidence_matches_window(&self.rows[index], sample, filter, window, anchor)
                })
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid syscall comparison row or evidence index",
            ));
        }
        let [working, failing] = coverage.sources;
        let [working_pid_filter, failing_pid_filter] = scope.pids();
        let report = Report {
            schema_version: SCHEMA_VERSION,
            working: source(&self.traces[0], working),
            failing: source(&self.traces[1], failing),
            filter,
            include_timing: scope.include_timing(),
            change_kind: scope.kind(),
            alignment_filter: scope.alignment(),
            working_pid_filter,
            failing_pid_filter,
            time_window: scope.time_window(),
            unplaced_time_changes: (unplaced_time_changes != 0).then_some(unplaced_time_changes),
            timing_thresholds: self.timing_thresholds.custom(),
            limited: self.limited_for(scope.includes(Kind::Timing)),
            timing_limited: self.timing_limited.then_some(true),
            total_changes: self.rows.len(),
            timing_anchor: anchor.map(|anchor| AnchorReport::from_comparison(self, anchor)),
            capture_preset_mismatch: coverage.preset_mismatch,
            change_check,
            changes: Changes {
                comparison: self,
                rows,
                anchor,
            },
        };
        let mut output = BoundedWriter::new(output, MAX_REPORT_BYTES, REPORT_TOO_LARGE);
        serde_json::to_writer(&mut output, &report).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

fn report_filter(query: &str) -> &str {
    let query = &query[..query
        .char_indices()
        .nth(MAX_QUERY_CHARS)
        .map_or(query.len(), |(index, _)| index)];
    query.trim()
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeCheckStatus {
    Unchanged,
    Changed,
    Inconclusive,
}

#[derive(Serialize)]
struct ChangeCheck {
    status: ChangeCheckStatus,
    confirmed_changes: usize,
    uncertain_changes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    excluded_uncertain_changes: Option<usize>,
    working_incomplete_records: usize,
    failing_incomplete_records: usize,
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    working: Source<'a>,
    failing: Source<'a>,
    filter: &'a str,
    include_timing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    change_kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alignment_filter: Option<Alignment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    working_pid_filter: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failing_pid_filter: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    time_window: Option<TimeWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unplaced_time_changes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timing_thresholds: Option<TimingThresholds>,
    limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    timing_limited: Option<bool>,
    total_changes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    timing_anchor: Option<AnchorReport<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_preset_mismatch: Option<CapturePresetMismatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change_check: Option<ChangeCheck>,
    changes: Changes<'a>,
}

#[derive(Serialize)]
struct AnchorReport<'a> {
    syscall: &'a str,
    working: AnchorSource<'a>,
    failing: AnchorSource<'a>,
}

#[derive(Serialize)]
struct AnchorSource<'a> {
    file_number: usize,
    #[serde(flatten)]
    source: Line<'a>,
}

impl<'a> AnchorReport<'a> {
    fn from_comparison(comparison: &'a Comparison, anchor: TimingAnchor) -> Self {
        let [working, failing] = [0, 1].map(|side| {
            let trace = &comparison.traces[side];
            let raw = trace.events[anchor.event(side)].first;
            AnchorSource {
                file_number: raw.source_number(),
                source: Line {
                    file_name: file_name(trace.original(raw).0),
                    line: raw.line,
                },
            }
        });
        Self {
            syscall: &comparison.traces[0].events[anchor.event(0)].name,
            working,
            failing,
        }
    }
}

#[derive(Serialize)]
struct Source<'a> {
    file_names: Vec<Cow<'a, str>>,
    events: usize,
    merge_order: &'static str,
    #[serde(flatten)]
    capture: SourceCapture,
}

fn source(trace: &Trace, capture: SourceCapture) -> Source<'_> {
    Source {
        file_names: trace
            .sources
            .iter()
            .map(|file| file_name(&file.path))
            .collect(),
        events: trace.events.len(),
        merge_order: match trace.merge_order {
            MergeOrder::File => "file",
            MergeOrder::Epoch => "epoch",
            MergeOrder::Clock { .. } => "clock",
        },
        capture,
    }
}

struct Changes<'a> {
    comparison: &'a Comparison,
    rows: &'a [(usize, usize)],
    anchor: Option<TimingAnchor>,
}

impl Serialize for Changes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let comparison = self.comparison;
        let first = comparison.first_divergence();
        let mut changes = serializer.serialize_seq(Some(self.rows.len()))?;
        for &(index, sample) in self.rows {
            let row = &comparison.rows[index];
            let [working_count, failing_count] = row.counts();
            let [working_result, failing_result] =
                row.result.each_ref().map(|value| value.as_deref());
            let [working_duration_ns, failing_duration_ns] = row.durations;
            let [working_pid, failing_pid] = row.pids;
            changes.serialize_element(&Change {
                kind: row.kind,
                syscall: &row.call,
                resource: &row.resource,
                executable: &row.process,
                working_pid,
                failing_pid,
                first_divergence: Some(index) == first,
                uncertain: row.uncertain,
                working_count,
                failing_count,
                count_delta: failing_count as i64 - working_count as i64,
                representative_working_result: working_result,
                representative_failing_result: failing_result,
                result_changes: row.result_changes,
                working_duration_ns,
                failing_duration_ns,
                duration_delta_ms: working_duration_ns
                    .zip(failing_duration_ns)
                    .map(|(working, failing)| duration_delta_ms(working, failing)),
                evidence_pair: sample + 1,
                evidence_pairs: row.evidence_count(),
                working_evidence: evidence(comparison, row, 0, sample, self.anchor),
                failing_evidence: evidence(comparison, row, 1, sample, self.anchor),
            })?;
        }
        changes.end()
    }
}

#[derive(Serialize)]
struct Change<'a> {
    kind: Kind,
    syscall: &'a str,
    resource: &'a str,
    executable: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    working_pid: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failing_pid: Option<NonZeroU32>,
    first_divergence: bool,
    uncertain: bool,
    working_count: usize,
    failing_count: usize,
    count_delta: i64,
    representative_working_result: Option<&'a str>,
    representative_failing_result: Option<&'a str>,
    result_changes: usize,
    working_duration_ns: Option<u64>,
    failing_duration_ns: Option<u64>,
    duration_delta_ms: Option<f64>,
    evidence_pair: usize,
    evidence_pairs: usize,
    working_evidence: Option<Evidence<'a>>,
    failing_evidence: Option<Evidence<'a>>,
}

#[derive(Serialize)]
struct Evidence<'a> {
    pid: Option<u32>,
    outcome: Outcome,
    errno: Option<&'a str>,
    elapsed_ns: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset_from_anchor_ns: Option<i128>,
    duration_ns: Option<u64>,
    sources: Vec<Line<'a>>,
}

#[derive(Serialize)]
struct Line<'a> {
    file_name: Cow<'a, str>,
    line: u32,
}

fn evidence<'a>(
    comparison: &'a Comparison,
    row: &Row,
    side: usize,
    sample: usize,
    anchor: Option<TimingAnchor>,
) -> Option<Evidence<'a>> {
    let trace = &comparison.traces[side];
    let index = comparison.event(row, side, sample)?;
    let event = &trace.events[index];
    Some(Evidence {
        pid: event.pid,
        outcome: event.outcome,
        errno: event.error.as_deref(),
        elapsed_ns: trace.relative_start(index),
        offset_from_anchor_ns: anchor
            .and_then(|anchor| comparison.offset_from_anchor_ns(anchor, side, index)),
        duration_ns: event.duration,
        sources: event
            .originals()
            .map(|raw| Line {
                file_name: file_name(trace.original(raw).0),
                line: raw.line,
            })
            .collect(),
    })
}

fn file_name(path: &Path) -> Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}
