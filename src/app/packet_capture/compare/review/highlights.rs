use super::*;
use crate::app::openrouter_assistance::packets::Source;
use std::{cmp::Reverse, collections::BTreeMap, ops::RangeInclusive};

// Use the original chart grid even for a rescan. A shorter interval can have a
// finer internal grid than the one the user selected in the comparison.
pub(in crate::app::packet_capture::compare) fn append(
    text: &mut String,
    source: &mut Source,
    whole: &PacketCaptureComparison,
    scope: Option<RangeInclusive<usize>>,
) {
    let Some(chart) = &whole.timeline else { return };
    let scope = scope.unwrap_or_else(|| 0..=chart.buckets.len().saturating_sub(1));
    let Some(rows) = chart.buckets.get(scope.clone()) else {
        return;
    };
    let mut highlights = BTreeMap::<usize, Vec<&str>>::new();
    let Some((peak, _)) = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.before.is_some() || row.after.is_some())
        .max_by_key(|(i, row)| {
            (
                u64::from(row.before.map_or(0, |v| v.packets))
                    + u64::from(row.after.map_or(0, |v| v.packets)),
                Reverse(*i),
            )
        })
    else {
        return;
    };
    highlights.entry(peak).or_default().push("busiest combined");
    let paired = rows.iter().enumerate().filter_map(|(i, row)| {
        let (a, b) = (row.before?, row.after?);
        Some((
            i,
            [
                i128::from(b.packets) - i128::from(a.packets),
                i128::from(b.captured_bytes) - i128::from(a.captured_bytes),
            ],
        ))
    });
    let covered = paired.clone().count();
    let complete = [&whole.before, &whole.after]
        .iter()
        .all(|side| side.complete && side.timestamped_packets == side.packets);
    if complete {
        for (measure, direction, label) in [
            (0, 1, "largest packet rise"),
            (0, -1, "largest packet drop"),
            (1, 1, "largest captured byte rise"),
            (1, -1, "largest captured byte drop"),
        ] {
            if let Some((i, _)) = paired
                .clone()
                .map(|(i, delta)| (i, delta[measure] * direction))
                .filter(|(_, amount)| *amount > 0)
                .max_by_key(|&(i, amount)| (amount, Reverse(i)))
            {
                highlights.entry(i).or_default().push(label);
            }
        }
    }
    let alignment = alignment(chart.uses_recorded_origins);
    let _ = writeln!(
        text,
        "\nElapsed chart · All traffic · Aligned to {alignment}"
    );
    let _ = writeln!(
        text,
        "{} of {} intervals overlap both timestamp spans · {} highlights",
        covered,
        rows.len(),
        highlights.len()
    );
    if !complete {
        text.push_str(
            "Partial scan or missing timestamps · Showing only the busiest observed interval\n",
        );
    }
    for (relative, reasons) in highlights {
        let index = scope.start() + relative;
        let Some(interval) = chart.offset_interval(index) else {
            continue;
        };
        let row = rows[relative];
        let [before, after] = [row.before, row.after].map(|counts| {
            counts.map_or_else(
                || "outside timestamped coverage".into(),
                |v| format!("{} packets, {} captured bytes", v.packets, v.captured_bytes),
            )
        });
        source.highlight(
            text,
            index,
            timeline::interval_label(interval),
            &format!("Before {before} · After {after} · {}", reasons.join(", ")),
        );
    }
}

fn alignment(recorded: bool) -> &'static str {
    if recorded {
        "recorded capture origins"
    } else {
        "each file's first timestamped record"
    }
}

pub(in crate::app::packet_capture::compare) fn range_summary(
    whole: &PacketCaptureComparison,
    range: RangeInclusive<usize>,
) -> Option<(String, String)> {
    let chart = whole.timeline.as_ref()?;
    let label = timeline::interval_label(chart.offset_range(range.clone())?);
    let bins = range.end() - range.start() + 1;
    let [before, after] = [(0, &whole.before), (1, &whole.after)].map(|(index, side)| {
        let mut line = match chart.observe_range(index, range.clone()) {
            Some(observed) => format!(
                "{} packets, {} captured bytes, {}/{bins} bins covered",
                observed.totals.packets, observed.totals.captured_bytes, observed.covered_buckets
            ),
            None => format!("outside timestamped coverage, 0/{bins} bins covered"),
        };
        if !side.complete {
            line.push_str(", partial scan");
        }
        if side.timestamped_packets != side.packets {
            line.push_str(", untimestamped packets excluded");
        }
        line
    });
    Some((
        label,
        format!(
            "All traffic · Aligned to {} · Before {before} · After {after}",
            alignment(chart.uses_recorded_origins)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::packet_capture::LocalPacketCapture;
    use std::{fs, path::Path, sync::Arc};

    fn fixture(path: &Path, timestamps: &[u32]) -> LocalPacketCapture {
        // A tiny synthetic classic pcap with one-byte records.
        let mut file = vec![
            0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 101, 0, 0, 0,
        ];
        for &micros in timestamps {
            for field in [123456789, micros, 1, 1] {
                file.extend(field.to_le_bytes());
            }
            file.push(0);
        }
        fs::write(path, file).unwrap();
        LocalPacketCapture::open(path.to_owned()).unwrap()
    }

    fn preview(before: &[u32], after: &[u32], scope: Option<RangeInclusive<usize>>) -> String {
        let dir = tempfile::tempdir().unwrap();
        let comparison = PacketCaptureComparison::new(
            &fixture(&dir.path().join("first.pcap"), before),
            &fixture(&dir.path().join("second.pcap"), after),
        );
        let mut text = String::new();
        append(
            &mut text,
            &mut Source::new(&Arc::new(())),
            &comparison,
            scope,
        );
        text
    }

    #[test]
    fn attached_totals_distinguish_partial_empty_and_missing_coverage() {
        let dir = tempfile::tempdir().unwrap();
        let comparison = PacketCaptureComparison::new(
            &fixture(&dir.path().join("first.pcap"), &[0, 2, 4]),
            &fixture(&dir.path().join("second.pcap"), &[0, 1]),
        );
        let (label, text) = range_summary(&comparison, 1..=3).unwrap();
        assert_eq!(label, "+0.000001 to +0.000004 s");
        assert!(text.contains("Before 1 packets, 1 captured bytes, 3/3 bins covered"));
        assert!(text.contains("After 1 packets, 1 captured bytes, 1/3 bins covered"));
        let (_, text) = range_summary(&comparison, 3..=3).unwrap();
        assert!(text.contains("Before 0 packets, 0 captured bytes, 1/1 bins covered"));
        assert!(text.contains("After outside timestamped coverage, 0/1 bins covered"));
        assert!(!text.contains("123456789") && !text.contains("pcap"));
        assert!(range_summary(&comparison, 2..=7).is_none());
    }

    #[test]
    fn observed_gaps_are_zero_and_outside_coverage_cannot_win_a_drop() {
        let text = preview(&[0, 1, 1, 3, 5, 5, 5, 5], &[0, 2, 2, 3], None);
        assert!(text.contains("4 of 6 intervals overlap"));
        assert!(text.contains("[packet-bin:2]") && text.contains("largest packet drop"));
        assert!(text.contains("[packet-bin:3]") && text.contains("largest packet rise"));
        assert!(text.contains("Before 0 packets"));
        assert!(text.contains("After outside timestamped coverage · busiest combined"));
        assert_eq!(text.matches("[packet-bin:").count(), 3);
        assert!(!text.contains("123456789") && !text.contains("pcap"));
    }

    #[test]
    fn scoped_chart_uses_absolute_bucket_indices_and_earliest_ties() {
        let text = preview(&[0, 0, 0, 3], &[0, 1, 2, 3], Some(1..=2));
        assert!(text.contains("2 of 2 intervals overlap"));
        assert_eq!(text.matches("[packet-bin:").count(), 1);
        assert!(text.contains("[packet-bin:2] +0.000001 to +0.000002 s"));
        assert!(text.contains("busiest combined, largest packet rise, largest captured byte rise"));
    }
}
