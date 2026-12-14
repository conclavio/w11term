//! Local summaries use the chart's original grid. Only relative times and
//! aggregate observations enter a draft, including when a scan stopped early.
use super::*;
use crate::app::openrouter_assistance::packets::Source;

pub(super) fn preview(
    capture: &Arc<LocalPacketCapture>,
    bins: RangeInclusive<usize>,
) -> Option<(Source, String)> {
    let (label, counts) = summary(capture, bins.clone())?;
    Some(Source::interval(capture, bins, label, &counts))
}

pub(in crate::app::packet_capture) fn summary(
    capture: &LocalPacketCapture,
    bins: RangeInclusive<usize>,
) -> Option<(String, String)> {
    let summary = &capture.summary;
    let chart = summary.timeline.as_ref()?;
    let origin = chart.start_unix_ns()?;
    let selected = chart.selection(Some(bins))?;
    let start = selected.bounds.start;
    let end = selected.bounds.end;
    let label = compare::interval_label(start - origin..end - origin);
    let len = selected.bins.end() - selected.bins.start() + 1;
    let active = chart
        .buckets()
        .skip(*selected.bins.start())
        .take(len)
        .filter(|bin| bin.packets > 0)
        .count();
    let width = seconds_text(chart.bucket_width_ns());
    let total = selected.totals;
    let mut counts = format!(
        "{} · {} captured bytes · Bins with packets {active} of {len} · {width} s per bin",
        packets(total.packets),
        total.captured_bytes
    );
    let stats = &summary.stats;
    let (first, last) = stats.timestamp_bounds_ns()?;
    if start < first || end - 1 > last {
        counts.push_str(" · Range extends beyond recorded timestamps");
    }
    if summary.issue.is_some() {
        counts.push_str(" · Incomplete file scan");
    }
    if stats.timestamped_packets < stats.packets {
        counts.push_str(" · File includes untimed records excluded here");
    }
    if stats.truncated_packets > 0 {
        counts.push_str(" · File includes truncated packets");
    }
    Some((label, counts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_partial_data_are_qualified_without_disclosing_file_details() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = timeline_fixture(&dir.path().join("private.pcap"), &[0, 0, 5]);
        file.summary.issue = Some("sensitive parser diagnostic".into());
        file.summary.stats.packets += 1;
        file.summary.stats.truncated_packets = 1;
        let (_, preview) = preview(&Arc::new(file), 0..=5).unwrap();
        assert!(preview.contains("[packet-range:1-6] +0.000 to +0.000006 s"));
        assert!(preview.contains("3 packets · 3 captured bytes · Bins with packets 2 of 6"));
        for label in [
            "Incomplete file scan",
            "untimed records",
            "truncated packets",
            "beyond recorded timestamps",
        ] {
            assert!(preview.contains(label), "{preview}");
        }
        for private in ["private", "123456789", "sensitive"] {
            assert!(!preview.contains(private), "{preview}");
        }
    }

    #[test]
    fn a_gap_is_an_observation_and_out_of_range_selections_have_no_preview() {
        let dir = tempfile::tempdir().unwrap();
        let file = Arc::new(timeline_fixture(&dir.path().join("gap.pcap"), &[1, 4]));
        let (label, counts) = summary(&file, 1..=2).unwrap();
        assert_eq!(label, "+0.000001 to +0.000003 s");
        assert_eq!(
            counts,
            "0 packets · 0 captured bytes · Bins with packets 0 of 2 · 0.000001 s per bin"
        );
        assert!(preview(&file, 1..=4).is_none());
        assert!(preview(&file, usize::MAX..=usize::MAX).is_none());
    }
}
