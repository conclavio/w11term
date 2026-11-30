use super::{
    CaptureExcerptPair, CaptureExcerptPlan, CaptureReportVerification, LocalCapture, ScanScope,
    SourceStamp,
    excerpt::{ExcerptSelection, validate_endpoints},
    ip_protocol_label,
    summary::{PacketStats, Traffic},
};
use crate::prompts::sanitize_single_line;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, Serializer};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fmt,
    io::{self, BufWriter, Write},
    net::{IpAddr, SocketAddr},
    num::NonZeroU128,
    ops::Range,
    path::{Path, PathBuf},
};

mod protocols;
mod rates;
mod timeline;
mod window;
use protocols::{ProtocolChange, TcpFlagComparison};
use rates::{AverageRateComparison, RateSample};
use timeline::TimelineComparison;
use window::ComparedWindow;

#[derive(Serialize)]
pub struct CaptureComparison {
    schema_version: u8,
    pub before: CaptureSide,
    pub after: CaptureSide,
    pub totals_delta: Option<CountsDelta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<SelectedTraffic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<SelectedTraffic>,
    pub average_rates: AverageRateComparison,
    pub timeline: Option<TimelineComparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<ComparedWindow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clip_history: Vec<ExcerptSelection>,
    pub protocol_changes: Vec<ProtocolChange>,
    pub tcp_flag_comparison: Option<TcpFlagComparison>,
    pub conversation_changes: Vec<ConversationChange>,
    pub transport_changes: Vec<ConversationChange>,
    pub rate_only_changes: RateOnlyChanges,
    #[serde(skip)]
    source_stamps: [SourceStamp; 2],
    #[serde(skip)]
    clock_origins: [Option<i128>; 2],
}

#[derive(Serialize)]
pub struct RateOnlyChanges {
    pub ip_conversations: Vec<ConversationChange>,
    pub transport_conversations: Vec<ConversationChange>,
}

#[derive(Serialize)]
pub struct CaptureSide {
    pub file_name: String,
    pub format: &'static str,
    pub packets: u32,
    pub captured_bytes: u64,
    pub original_bytes: u64,
    pub truncated_packets: u32,
    pub timestamped_packets: u32,
    #[serde(serialize_with = "serialize_span")]
    pub timestamp_span_ns: Option<u128>,
    pub unclassified_packets: u32,
    pub untracked_packets: u32,
    pub unresolved_protocol_packets: u32,
    pub fragmented_packets: u32,
    pub packets_without_ports: u32,
    pub transport_untracked_packets: u32,
    pub complete: bool,
    pub issue: Option<String>,
}

#[derive(Serialize)]
pub struct CountsDelta {
    pub packets: i64,
    pub captured_bytes: i64,
    pub original_bytes: i64,
    pub truncated_packets: i64,
}

impl CountsDelta {
    fn between(before: &PacketStats, after: &PacketStats) -> Self {
        Self {
            packets: i64::from(after.packets) - i64::from(before.packets),
            captured_bytes: bytes_delta(before.captured_bytes, after.captured_bytes),
            original_bytes: bytes_delta(before.original_bytes, after.original_bytes),
            truncated_packets: i64::from(after.truncated_packets)
                - i64::from(before.truncated_packets),
        }
    }
}

#[derive(Serialize)]
pub struct SelectedTraffic {
    #[serde(flatten)]
    pub target: BudgetTarget,
    pub before: SelectedSide,
    pub after: SelectedSide,
    pub totals_delta: Option<CountsDelta>,
}

impl SelectedTraffic {
    fn from_scans(sources: [&LocalCapture; 2], complete: bool) -> Option<Self> {
        let [before, after] = sources.map(|source| source.summary.selected_traffic.as_ref());
        let (before, after) = before.zip(after)?;
        let resolved = before.unresolved_packets == 0 && after.unresolved_packets == 0;
        Some(Self {
            target: before.target,
            before: SelectedSide::new(&before.stats, before.unresolved_packets),
            after: SelectedSide::new(&after.stats, after.unresolved_packets),
            totals_delta: (complete && resolved)
                .then(|| CountsDelta::between(&before.stats, &after.stats)),
        })
    }
}

#[derive(Serialize)]
pub struct SelectedSide {
    pub packets: u32,
    pub captured_bytes: u64,
    pub original_bytes: u64,
    pub truncated_packets: u32,
    pub unresolved_packets: u32,
}

impl SelectedSide {
    fn new(stats: &PacketStats, unresolved_packets: u32) -> Self {
        Self {
            packets: stats.packets,
            captured_bytes: stats.captured_bytes,
            original_bytes: stats.original_bytes,
            truncated_packets: stats.truncated_packets,
            unresolved_packets,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum BudgetTarget {
    Conversation {
        endpoints: ConversationEndpoints,
    },
    Service {
        protocol: u8,
        endpoint: ServiceEndpoint,
    },
}

impl BudgetTarget {
    fn validate(self) -> Result<()> {
        match self {
            Self::Conversation { endpoints } => validate_endpoints(endpoints),
            Self::Service { protocol, endpoint } => {
                ensure!(matches!(protocol, 6 | 17), "Choose a TCP or UDP service");
                ensure!(
                    !matches!(endpoint, ServiceEndpoint::Socket(SocketAddr::V6(v6)) if v6.scope_id() != 0),
                    "Use IPv6 addresses without interface scope identifiers"
                );
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum ServiceEndpoint {
    Port(u16),
    Socket(SocketAddr),
}

#[derive(Serialize)]
pub struct ConversationChange {
    #[serde(flatten)]
    pub endpoints: ConversationEndpoints,
    pub before: Option<DirectionalTraffic>,
    pub after: Option<DirectionalTraffic>,
    pub delta: Option<TrafficDelta>,
    pub average_rates: Option<AverageRateComparison>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ConversationEndpoints {
    Ip {
        a: IpAddr,
        b: IpAddr,
    },
    Transport {
        protocol: u8,
        a: SocketAddr,
        b: SocketAddr,
    },
}

impl fmt::Display for ConversationEndpoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ip { a, b } => write!(f, "{a} ↔ {b}"),
            Self::Transport { protocol, a, b } => {
                write!(f, "{} · {a} ↔ {b}", ip_protocol_label(*protocol))
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DirectionalTraffic {
    pub a_to_b: Traffic,
    pub b_to_a: Traffic,
}

impl DirectionalTraffic {
    pub fn total(self) -> Traffic {
        Traffic {
            packets: self.a_to_b.packets + self.b_to_a.packets,
            captured_bytes: self.a_to_b.captured_bytes + self.b_to_a.captured_bytes,
        }
    }
}

#[derive(Serialize)]
pub struct TrafficDelta {
    pub packets: i64,
    pub captured_bytes: i64,
}

impl TrafficDelta {
    fn between(before: Traffic, after: Traffic) -> Self {
        Self {
            packets: i64::from(after.packets) - i64::from(before.packets),
            captured_bytes: bytes_delta(before.captured_bytes, after.captured_bytes),
        }
    }
}

impl CaptureComparison {
    pub fn new(before: &LocalCapture, after: &LocalCapture) -> Self {
        Self::from_scans([before, after], None)
    }

    /// Compare the same whole-capture scans in the opposite order, with role-specific provenance.
    pub fn with_swapped_sources(&self, [before, after]: [&LocalCapture; 2]) -> Self {
        let mut swapped = Self::new(after, before);
        swapped.clip_history.clone_from(&self.clip_history);
        for selection in &mut swapped.clip_history {
            selection.swap_sides();
        }
        swapped
    }

    pub fn compare_elapsed(paths: [PathBuf; 2], offsets: Range<i128>) -> Result<Self> {
        Self::scan_elapsed(paths, offsets, [None; 2], [None; 2])
    }

    /// Verify a supplied digest and read that side through the same file handle.
    pub fn compare_with_reports(
        paths: [PathBuf; 2],
        offsets: Option<Range<i128>>,
        reports: [Option<&Path>; 2],
    ) -> Result<(Self, [Option<CaptureReportVerification>; 2])> {
        Self::compare_scoped(
            paths,
            ScanScope {
                elapsed: offsets,
                target: None,
            },
            reports,
        )
    }

    /// Scan both directions of one pair or service, independently of summary tracking limits.
    pub fn compare_selected(
        paths: [PathBuf; 2],
        offsets: Option<Range<i128>>,
        target: BudgetTarget,
        reports: [Option<&Path>; 2],
    ) -> Result<(Self, [Option<CaptureReportVerification>; 2])> {
        target.validate()?;
        Self::compare_scoped(
            paths,
            ScanScope {
                elapsed: offsets,
                target: Some(target),
            },
            reports,
        )
    }

    fn compare_scoped(
        paths: [PathBuf; 2],
        scope: ScanScope,
        reports: [Option<&Path>; 2],
    ) -> Result<(Self, [Option<CaptureReportVerification>; 2])> {
        ensure!(
            scope.elapsed.as_ref().is_none_or(|range| !range.is_empty()),
            "Choose a nonempty elapsed interval"
        );
        let scan = |path, report| match report {
            Some(report) => LocalCapture::scan_with_report(path, report, scope.clone())
                .map(|(capture, verified)| (capture, Some(verified))),
            None => {
                LocalCapture::scan(path, scope.clone(), None, None).map(|capture| (capture, None))
            }
        };
        let [before_path, after_path] = paths;
        let [before_report, after_report] = reports;
        let (before, before_report) =
            scan(before_path, before_report).context("Opening the Before capture")?;
        let (after, after_report) =
            scan(after_path, after_report).context("Opening the After capture")?;
        let comparison = match scope.elapsed {
            Some(offsets) => Self::from_elapsed_scans([&before, &after], offsets)?,
            None => Self::new(&before, &after),
        };
        Ok((comparison, [before_report, after_report]))
    }

    /// Compare a portable pair using the recorded clocks when a manifest is present.
    pub fn compare_excerpt_folder(folder: &Path, offsets: Option<Range<i128>>) -> Result<Self> {
        Self::compare_excerpt_scope(
            folder,
            ScanScope {
                elapsed: offsets,
                target: None,
            },
        )
    }

    pub fn compare_excerpt_selected(
        folder: &Path,
        offsets: Option<Range<i128>>,
        target: BudgetTarget,
    ) -> Result<Self> {
        target.validate()?;
        Self::compare_excerpt_scope(
            folder,
            ScanScope {
                elapsed: offsets,
                target: Some(target),
            },
        )
    }

    fn compare_excerpt_scope(folder: &Path, scope: ScanScope) -> Result<Self> {
        ensure!(
            scope.elapsed.as_ref().is_none_or(|range| !range.is_empty()),
            "Choose a nonempty elapsed interval"
        );
        let paths = CaptureExcerptPair::paths_in(folder)?;
        let offsets = scope.elapsed.clone();
        let [before, after] = CaptureExcerptPair::scan(paths, scope)?;
        match offsets {
            Some(offsets) => Self::from_elapsed_scans([&before, &after], offsets),
            None => Ok(Self::new(&before, &after)),
        }
    }

    pub fn prepare_excerpt(
        &self,
        source: usize,
        path: PathBuf,
        bounds: Range<i128>,
    ) -> Result<CaptureExcerptPlan> {
        let stamp = *self
            .source_stamps
            .get(source)
            .context("Choose the Before or After capture")?;
        CaptureExcerptPlan::absolute(path, bounds, stamp)
    }

    pub fn prepare_conversation_excerpt(
        &self,
        source: usize,
        path: PathBuf,
        endpoints: ConversationEndpoints,
        bounds: Option<Range<i128>>,
    ) -> Result<CaptureExcerptPlan> {
        let stamp = *self
            .source_stamps
            .get(source)
            .context("Choose the Before or After capture")?;
        CaptureExcerptPlan::conversation_absolute(path, endpoints, bounds, stamp)
    }

    pub fn prepare_paired_excerpts(
        &self,
        paths: [PathBuf; 2],
        endpoints: Option<ConversationEndpoints>,
        intervals: [Option<Range<i128>>; 2],
    ) -> Result<super::CaptureExcerptPairPlan> {
        let prepare = |side, path, bounds| match endpoints {
            Some(endpoints) => self.prepare_conversation_excerpt(side, path, endpoints, bounds),
            None => self.prepare_excerpt(side, path, bounds.context("Select an elapsed interval")?),
        };
        let [before, after] = paths;
        let [before_bounds, after_bounds] = intervals;
        Ok(super::CaptureExcerptPairPlan::new(
            [
                prepare(0, before, before_bounds).context("Preparing the Before excerpt")?,
                prepare(1, after, after_bounds).context("Preparing the After excerpt")?,
            ],
            self.clock_origins,
            self.clip_history.clone(),
        ))
    }

    pub fn rescan_elapsed(&self, paths: [PathBuf; 2], offsets: Range<i128>) -> Result<Self> {
        let mut comparison = Self::scan_elapsed(
            paths,
            offsets,
            self.source_stamps.map(Some),
            self.clock_origins,
        )?;
        comparison.clip_history.clone_from(&self.clip_history);
        Ok(comparison)
    }

    fn scan_elapsed(
        paths: [PathBuf; 2],
        offsets: Range<i128>,
        stamps: [Option<SourceStamp>; 2],
        origins: [Option<i128>; 2],
    ) -> Result<Self> {
        ensure!(
            offsets.start < offsets.end,
            "Choose a nonempty elapsed interval"
        );
        let [before_path, after_path] = paths;
        let scope = ScanScope {
            elapsed: Some(offsets.clone()),
            target: None,
        };
        let before = LocalCapture::scan(before_path, scope.clone(), stamps[0], origins[0])
            .context("Scanning the before capture")?;
        let after = LocalCapture::scan(after_path, scope, stamps[1], origins[1])
            .context("Scanning the after capture")?;
        Self::from_elapsed_scans([&before, &after], offsets)
    }

    fn from_elapsed_scans(sources: [&LocalCapture; 2], offsets: Range<i128>) -> Result<Self> {
        let window = ComparedWindow::new(sources, offsets)?;
        Ok(Self::from_scans(sources, Some(window)))
    }

    fn from_scans(sources: [&LocalCapture; 2], window: Option<ComparedWindow>) -> Self {
        let [before, after] = sources.map(CaptureSide::from);
        let clip_history = match sources.map(|source| source.clip_history.as_ref()) {
            [Some(before), Some(after)] if std::sync::Arc::ptr_eq(before, after) => before.to_vec(),
            _ => Vec::new(),
        };
        let sides = [&before, &after];
        let scan_complete = sides.map(|side| side.complete);
        let comparable = window.as_ref().map_or(scan_complete, |window| {
            [&window.before, &window.after]
                .map(|side| side.span_covers_window && side.untimestamped_packets == 0)
        });
        let comparable = std::array::from_fn(|i| scan_complete[i] && comparable[i]);
        let complete = comparable == [true; 2];
        let (protocol_changes, tcp_flag_comparison) = protocols::compare(
            &sources[0].summary.ip_protocols,
            &sources[1].summary.ip_protocols,
            complete,
        );
        let timeline = TimelineComparison::new(
            sources.map(|source| source.summary.relative_timeline.as_ref()),
            sources
                .iter()
                .any(|source| source.comparison_origin.is_some()),
        );
        let totals_delta = complete
            .then(|| CountsDelta::between(&sources[0].summary.stats, &sources[1].summary.stats));
        let (conversation, service) = match SelectedTraffic::from_scans(sources, complete) {
            Some(selected) if matches!(selected.target, BudgetTarget::Service { .. }) => {
                (None, Some(selected))
            }
            conversation => (conversation, None),
        };
        let rate_spans = window.as_ref().map_or_else(
            || sides.map(CaptureSide::average_rate_span),
            |window| {
                comparable.map(|covered| {
                    NonZeroU128::new(window.end_offset_ns.abs_diff(window.start_offset_ns))
                        .filter(|_| covered)
                })
            },
        );
        let average_rates = AverageRateComparison::new(
            sides.map(|side| {
                Some(RateSample {
                    traffic: Traffic {
                        packets: side.packets,
                        captured_bytes: side.captured_bytes,
                    },
                    original_bytes: Some(side.original_bytes),
                })
            }),
            rate_spans,
        );
        let (conversation_changes, ip_rate_only) = compare_pairs(
            sources.map(|source| {
                source.summary.conversations.pairs().map(|pair| {
                    (
                        ConversationEndpoints::Ip {
                            a: pair.a,
                            b: pair.b,
                        },
                        DirectionalTraffic {
                            a_to_b: pair.a_to_b,
                            b_to_a: pair.b_to_a,
                        },
                    )
                })
            }),
            std::array::from_fn(|i| comparable[i] && sides[i].untracked_packets == 0),
            complete,
            rate_spans,
        );
        let (transport_changes, transport_rate_only) = compare_pairs(
            sources.map(|source| {
                source.summary.transport_conversations.pairs().map(|pair| {
                    (
                        ConversationEndpoints::Transport {
                            protocol: pair.protocol,
                            a: pair.a,
                            b: pair.b,
                        },
                        DirectionalTraffic {
                            a_to_b: pair.a_to_b,
                            b_to_a: pair.b_to_a,
                        },
                    )
                })
            }),
            std::array::from_fn(|i| {
                comparable[i]
                    && sides[i].has_port_coverage()
                    && sides[i].transport_untracked_packets == 0
            }),
            complete && sides.into_iter().all(CaptureSide::has_port_coverage),
            std::array::from_fn(|i| rate_spans[i].filter(|_| sides[i].has_port_coverage())),
        );
        Self {
            schema_version: 1,
            before,
            after,
            totals_delta,
            conversation,
            service,
            average_rates,
            timeline,
            window,
            clip_history,
            protocol_changes,
            tcp_flag_comparison,
            conversation_changes,
            transport_changes,
            rate_only_changes: RateOnlyChanges {
                ip_conversations: ip_rate_only,
                transport_conversations: transport_rate_only,
            },
            source_stamps: sources.map(|source| source.source_stamp),
            clock_origins: sources.map(|source| {
                source
                    .summary
                    .relative_timeline
                    .as_ref()
                    .map(|timeline| timeline.origin_unix_ns)
                    .or_else(|| source.summary.window.as_ref()?.origin)
            }),
        }
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer(&mut output, self).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }

    pub fn write_report(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        writeln!(output, "Packet capture comparison")?;
        if let Some(window) = &self.window {
            writeln!(
                output,
                "Elapsed interval · {:+} to {:+} ns",
                window.start_offset_ns, window.end_offset_ns
            )?;
        }
        if !self.clip_history.is_empty() {
            writeln!(output, "\nExported clip criteria")?;
            for clip in &self.clip_history {
                writeln!(output, "{clip}")?;
            }
        }
        for (index, (role, side)) in [("Before", &self.before), ("After", &self.after)]
            .into_iter()
            .enumerate()
        {
            writeln!(
                output,
                "\n{role} · {} · {}",
                sanitize_single_line(&side.file_name, usize::MAX),
                side.format
            )?;
            if let Some(window) = &self.window {
                let side = [&window.before, &window.after][index];
                writeln!(
                    output,
                    "Unix interval · {} to {} ns",
                    side.start_unix_ns, side.end_unix_ns
                )?;
                writeln!(
                    output,
                    "{} · {} untimestamped packets in source",
                    side.coverage_label(),
                    side.untimestamped_packets
                )?;
            }
            writeln!(
                output,
                "Packets {} · {} captured bytes · {} truncated · {} original bytes",
                side.packets, side.captured_bytes, side.truncated_packets, side.original_bytes
            )?;
            if let Some(span) = side.timestamp_span_ns {
                writeln!(
                    output,
                    "Timestamp span {span} ns · {} of {} packets timestamped",
                    side.timestamped_packets, side.packets
                )?;
            } else if self.window.is_some() {
                writeln!(output, "No observed packets in interval")?;
            } else {
                writeln!(output, "No usable timestamps")?;
            }
            writeln!(
                output,
                "Unclassified packets {} · Untracked packets {}",
                side.unclassified_packets, side.untracked_packets
            )?;
            writeln!(
                output,
                "Unresolved IP protocols {} · Fragmented IP packets {}",
                side.unresolved_protocol_packets, side.fragmented_packets
            )?;
            writeln!(
                output,
                "TCP/UDP packets without ports {} · Untracked TCP/UDP packets {}",
                side.packets_without_ports, side.transport_untracked_packets
            )?;
            if let Some(issue) = &side.issue {
                writeln!(
                    output,
                    "Partial scan · {}",
                    sanitize_single_line(issue, usize::MAX)
                )?;
            } else {
                writeln!(output, "Complete scan")?;
            }
        }
        if let Some(delta) = &self.totals_delta {
            writeln!(output, "\n{}", delta.summary(),)?;
        } else if self.window.is_some() {
            writeln!(
                output,
                "\nCapture deltas unavailable for incomplete interval coverage"
            )?;
        } else {
            writeln!(output, "\nCapture deltas unavailable for a partial scan")?;
        }
        writeln!(output, "\n{}", self.average_rates_label())?;
        for line in self.average_rates.report_lines() {
            writeln!(output, "{line}")?;
        }
        if let Some(timeline) = &self.timeline {
            timeline.write_report(&mut output)?;
        }
        writeln!(
            output,
            "\nIP protocol changes · {}",
            self.protocol_changes.len()
        )?;
        for change in &self.protocol_changes {
            writeln!(output, "{}", change.summary())?;
        }
        if let Some(flags) = &self.tcp_flag_comparison {
            for line in flags.report_lines() {
                writeln!(output, "{line}")?;
            }
        }
        write_conversation_changes(
            &mut output,
            "IP conversation changes",
            &self.conversation_changes,
        )?;
        write_conversation_changes(
            &mut output,
            "TCP and UDP conversation changes",
            &self.transport_changes,
        )?;
        for (heading, changes) in [
            (
                "IP conversations with rate-only changes",
                &self.rate_only_changes.ip_conversations,
            ),
            (
                "TCP and UDP conversations with rate-only changes",
                &self.rate_only_changes.transport_conversations,
            ),
        ] {
            if !changes.is_empty() {
                write_conversation_changes(&mut output, heading, changes)?;
            }
        }
        output.flush()
    }

    pub fn average_rates_label(&self) -> &'static str {
        if self.window.is_some() {
            "Average rates over the selected elapsed interval"
        } else {
            "Average rates over each recorded timestamp span"
        }
    }
}

fn compare_pairs<T: IntoIterator<Item = (ConversationEndpoints, DirectionalTraffic)>>(
    sources: [T; 2],
    missing_is_zero: [bool; 2],
    deltas_available: bool,
    rate_spans: [Option<NonZeroU128>; 2],
) -> (Vec<ConversationChange>, Vec<ConversationChange>) {
    let mut pairs: BTreeMap<_, [Option<DirectionalTraffic>; 2]> = BTreeMap::new();
    for (index, source) in sources.into_iter().enumerate() {
        for (endpoints, traffic) in source {
            pairs.entry(endpoints).or_default()[index] = Some(traffic);
        }
    }
    let mut changes: Vec<_> = pairs
        .into_iter()
        .filter_map(|(endpoints, [before, after])| {
            let before = before.or_else(|| missing_is_zero[0].then(DirectionalTraffic::default));
            let after = after.or_else(|| missing_is_zero[1].then(DirectionalTraffic::default));
            let totals = [before, after].map(|traffic| traffic.map(DirectionalTraffic::total));
            let average_rates = AverageRateComparison::new(
                totals.map(|total| total.map(RateSample::from)),
                rate_spans,
            );
            if before == after && !average_rates.changed() {
                return None;
            }
            let delta = totals[0]
                .zip(totals[1])
                .filter(|_| deltas_available)
                .map(|(before, after)| TrafficDelta::between(before, after));
            Some(ConversationChange {
                endpoints,
                before,
                after,
                delta,
                average_rates: average_rates.has_observation().then_some(average_rates),
            })
        })
        .collect();
    changes.sort_unstable_by_key(|change| {
        let rank = change.delta.as_ref().map(|delta| {
            (
                delta.captured_bytes.unsigned_abs(),
                delta.packets.unsigned_abs(),
            )
        });
        (Reverse(rank), change.endpoints)
    });
    changes
        .into_iter()
        .partition(|change| change.before != change.after)
}

fn write_conversation_changes(
    mut output: impl Write,
    heading: &str,
    changes: &[ConversationChange],
) -> io::Result<()> {
    writeln!(output, "\n{heading} · {}", changes.len())?;
    for change in changes {
        writeln!(output, "\n{}", change.endpoints)?;
        for (role, traffic) in [("Before", change.before), ("After", change.after)] {
            if let Some(traffic) = traffic {
                writeln!(
                    output,
                    "{role} · A to B {} packets, {} bytes · B to A {} packets, {} bytes",
                    traffic.a_to_b.packets,
                    traffic.a_to_b.captured_bytes,
                    traffic.b_to_a.packets,
                    traffic.b_to_a.captured_bytes
                )?;
            } else {
                writeln!(output, "{role} · Pair coverage unavailable")?;
            }
        }
        if let Some(delta) = &change.delta {
            writeln!(
                output,
                "Change · {:+} packets · {:+} captured bytes",
                delta.packets, delta.captured_bytes
            )?;
        } else {
            writeln!(output, "Change · Unavailable")?;
        }
        if let Some(rates) = change.average_rates {
            for line in rates.report_lines() {
                writeln!(output, "{line}")?;
            }
        }
    }
    Ok(())
}

impl CaptureSide {
    fn average_rate_span(&self) -> Option<NonZeroU128> {
        if self.complete && self.timestamped_packets == self.packets {
            self.timestamp_span_ns.and_then(NonZeroU128::new)
        } else {
            None
        }
    }

    fn has_port_coverage(&self) -> bool {
        self.complete && self.packets_without_ports == 0 && self.unresolved_protocol_packets == 0
    }
}

impl From<&LocalCapture> for CaptureSide {
    fn from(source: &LocalCapture) -> Self {
        let summary = &source.summary;
        let stats = &summary.stats;
        let conversations = &summary.conversations;
        Self {
            file_name: source
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            format: source.format_label(),
            packets: stats.packets,
            captured_bytes: stats.captured_bytes,
            original_bytes: stats.original_bytes,
            truncated_packets: stats.truncated_packets,
            timestamped_packets: stats.timestamped_packets,
            timestamp_span_ns: stats.span_ns(),
            unclassified_packets: conversations.unclassified_packets,
            untracked_packets: conversations.untracked_packets,
            unresolved_protocol_packets: summary.ip_protocols.unresolved_protocol_packets,
            fragmented_packets: summary.ip_protocols.fragmented_packets,
            packets_without_ports: summary.transport_conversations.packets_without_ports,
            transport_untracked_packets: summary.transport_conversations.untracked_packets,
            complete: summary.issue.is_none(),
            issue: summary.issue.clone(),
        }
    }
}

impl CountsDelta {
    pub fn summary(&self) -> String {
        format!(
            "Capture change · {:+} packets · {:+} captured bytes · {:+} truncated · {:+} original bytes",
            self.packets, self.captured_bytes, self.truncated_packets, self.original_bytes,
        )
    }
}

fn bytes_delta(before: u64, after: u64) -> i64 {
    // Counts are bounded by one million records of at most u32::MAX bytes each.
    after as i64 - before as i64
}

fn serialize_span<S: Serializer>(span: &Option<u128>, serializer: S) -> Result<S::Ok, S::Error> {
    span.map(|ns| ns.to_string()).serialize(serializer)
}
