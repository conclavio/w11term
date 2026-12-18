use super::*;
use w11term::ssh::health::process_io::history::Coverage;

pub(super) fn view(
    visit: &Visit,
    baseline: &SavedHistory,
    after: &Arc<Report>,
    after_label: Option<&str>,
    export_idle: bool,
    heading: &impl Fn(usize) -> View,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let before = &baseline.report;
    let [before_read, before_write] = series(&before.buckets);
    let [after_read, after_write] = series(&after.buckets);
    let scale = [before_read, before_write, after_read, after_write]
        .into_iter()
        .flatten()
        .flatten()
        .max()
        .unwrap_or(1)
        .max(1);
    let directions = [
        (
            "reads",
            "Read rate",
            "Before storage read rate",
            "After storage read rate",
            StorageDirection::Read,
            before_read,
            after_read,
        ),
        (
            "writes",
            "Write rate",
            "Before storage write rate",
            "After storage write rate",
            StorageDirection::Write,
            before_write,
            after_write,
        ),
    ];
    let mut rows = vec![
        KeyedView::new(
            "sources",
            pair(
                side("Before", Some(&baseline.label()), before),
                side("After", after_label, after),
            ),
        ),
        KeyedView::new(
            "budgets",
            budgets::view(visit, [before, after], export_idle, ctx),
        ),
        KeyedView::new(
            "scale",
            caption(&format!("Shared chart scale · 0–{}", format_rate(scale))),
        ),
    ];
    rows.extend(directions.into_iter().map(
        |(key, title, left, right, direction, before_points, after_points)| {
            let chart = |label, points| {
                plot(label, points, scale).unwrap_or_else(|| detail(label, "No measured rates"))
            };
            let coverage = [before, after].map(|side| side.coverage(direction));
            KeyedView::new(
                key,
                StackPanel::new().spacing(4.0).children((
                    pair(chart(left, before_points), chart(right, after_points)),
                    detail(title, &peak_comparison(coverage)),
                )),
            )
        },
    ));
    rows.push(KeyedView::new(
        "intervals",
        caption("5-second buckets aligned by age within each history"),
    ));
    rows.extend((0..HISTORY_SLOTS).map(|index| {
        let before = bucket_reading(before.buckets[index].as_ref());
        let after = bucket_reading(after.buckets[index].as_ref());
        KeyedView::new(
            format!("bucket-{index}"),
            StackPanel::new().spacing(2.0).children((
                heading(index),
                pair(caption(&before).into(), caption(&after).into()),
            )),
        )
    }));
    StackPanel::new()
        .min_width(420.0)
        .spacing(8.0)
        .keyed_children(rows)
}

fn side(label: &str, source: Option<&str>, report: &Report) -> View {
    let heading = KeyedView::new("side", TextBlock::new().text(label));
    let recording = source
        .is_none()
        .then(|| KeyedView::new("source", caption("Current recording")));
    let view = source.map_or(ReportView::Recording(None), ReportView::File);
    StackPanel::new().spacing(4.0).keyed_children(
        std::iter::once(heading)
            .chain(recording)
            .chain(metadata(report, view)),
    )
}

pub(super) fn pair(left: View, right: View) -> View {
    Grid::new()
        .columns([GridLength::STAR; 2])
        .column_spacing(16.0)
        .children((
            Border::new().content(left),
            Border::new().grid_column(1).content(right),
        ))
}

fn peak_comparison([before, after]: [Coverage<'_>; 2]) -> String {
    let readings = |label, coverage: &Coverage<'_>| {
        let observed = coverage.peak.as_ref().map_or_else(
            || "Unavailable".into(),
            |peak| format_rate(peak.bytes_per_second),
        );
        format!(
            "{label} {observed} · {} of {HISTORY_SLOTS} buckets measured",
            coverage.measured_buckets
        )
    };
    let mut summary = format!(
        "{}\n{}",
        readings("Before", &before),
        readings("After", &after)
    );
    if let (Some(before), Some(after)) = (before.peak, after.peak) {
        let change = w11term::diagnostic_text::signed_delta(
            before.bytes_per_second,
            after.bytes_per_second,
            format_rate,
        );
        summary.push_str(&format!("\nObserved peak change {change}"));
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_measured_zero_and_unavailable_peaks() {
        use w11term::ssh::health::process_io::{StorageInterval, history::Peak};

        let sample = Observation::new(
            chrono::DateTime::parse_from_rfc3339("2026-11-01T01:00:08-08:00").unwrap(),
            StorageInterval {
                elapsed: w11term::ssh::health::HISTORY_INTERVAL,
                read: Some(0),
                write: None,
            },
        );
        let coverage = |peak: Option<u64>, measured_buckets| Coverage {
            measured_buckets,
            peak: peak.map(|bytes_per_second| Peak {
                bytes_per_second,
                seconds_before_latest_interval: 0,
                sample: &sample,
            }),
        };
        let summary = peak_comparison([coverage(Some(0), 1), coverage(Some(2048), 2)]);
        assert!(summary.contains("Before 0 B/s · 1 of 24 buckets measured"));
        assert!(summary.contains("After 2.0 KiB/s · 2 of 24 buckets measured"));
        assert!(summary.contains("Observed peak change +2.0 KiB/s"));
        let unavailable = peak_comparison([coverage(None, 0), coverage(Some(2048), 2)]);
        assert!(unavailable.contains("Before Unavailable · 0 of 24 buckets measured"));
        assert!(!unavailable.contains("Observed peak change"));
    }
}
