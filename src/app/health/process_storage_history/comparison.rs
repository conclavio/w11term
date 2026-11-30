use super::*;

pub(super) fn view(before: &SavedHistory, after: &SavedHistory) -> View {
    let [before_read, before_write] = series(&before.report.buckets);
    let [after_read, after_write] = series(&after.report.buckets);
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
            before_read,
            after_read,
        ),
        (
            "writes",
            "Write rate",
            "Before storage write rate",
            "After storage write rate",
            before_write,
            after_write,
        ),
    ];
    let mut rows = vec![
        KeyedView::new(
            "sources",
            pair(side("Before", before), side("After", after)),
        ),
        KeyedView::new(
            "scale",
            caption(&format!("Shared chart scale · 0–{}", format_rate(scale))),
        ),
    ];
    rows.extend(
        directions
            .into_iter()
            .map(|(key, title, left, right, before, after)| {
                let chart = |label, points| {
                    plot(label, points, scale).unwrap_or_else(|| detail(label, "No measured rates"))
                };
                KeyedView::new(
                    key,
                    StackPanel::new().spacing(4.0).children((
                        pair(chart(left, before), chart(right, after)),
                        detail(title, &peak_comparison(&before, &after)),
                    )),
                )
            }),
    );
    rows.push(KeyedView::new(
        "intervals",
        caption("5-second buckets aligned by age within each history"),
    ));
    rows.extend((0..HISTORY_SLOTS).map(|index| {
        let before = bucket_reading(before.report.buckets[index].as_ref());
        let after = bucket_reading(after.report.buckets[index].as_ref());
        KeyedView::new(
            format!("bucket-{index}"),
            StackPanel::new().spacing(2.0).children((
                TextBlock::new().text(bucket_age(index)),
                pair(caption(&before).into(), caption(&after).into()),
            )),
        )
    }));
    StackPanel::new()
        .min_width(420.0)
        .spacing(8.0)
        .keyed_children(rows)
}

fn side(label: &str, history: &SavedHistory) -> View {
    let heading = KeyedView::new("side", TextBlock::new().text(label));
    StackPanel::new()
        .spacing(4.0)
        .keyed_children(std::iter::once(heading).chain(metadata(&history.path, &history.report)))
}

fn pair(left: View, right: View) -> View {
    Grid::new()
        .columns([GridLength::STAR; 2])
        .column_spacing(16.0)
        .children((
            Border::new().content(left),
            Border::new().grid_column(1).content(right),
        ))
}

fn peak_comparison(before: &Series, after: &Series) -> String {
    let peak = |series: &Series| series.iter().flatten().copied().max();
    let readings = |label, samples: &Series| {
        let observed = peak(samples).map_or_else(|| "Unavailable".into(), format_rate);
        format!(
            "{label} {observed} · {} of {HISTORY_SLOTS} buckets measured",
            samples.iter().flatten().count()
        )
    };
    let mut summary = format!(
        "{}\n{}",
        readings("Before", before),
        readings("After", after)
    );
    if let (Some(before), Some(after)) = (peak(before), peak(after)) {
        let change = w11term::diagnostic_text::signed_delta(before, after, format_rate);
        summary.push_str(&format!("\nObserved peak change {change}"));
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_observed_peaks_and_counts_zero_without_filling_gaps() {
        let mut before = [None; HISTORY_SLOTS];
        let mut after = [None; HISTORY_SLOTS];
        before[1] = Some(0);
        after[1] = Some(2048);
        after[3] = Some(1024);
        let summary = peak_comparison(&before, &after);
        assert!(summary.contains("Before 0 B/s · 1 of 24 buckets measured"));
        assert!(summary.contains("After 2.0 KiB/s · 2 of 24 buckets measured"));
        assert!(summary.contains("Observed peak change +2.0 KiB/s"));
        let unavailable = peak_comparison(&[None; HISTORY_SLOTS], &after);
        assert!(unavailable.contains("Before Unavailable · 0 of 24 buckets measured"));
        assert!(!unavailable.contains("Observed peak change"));
    }
}
