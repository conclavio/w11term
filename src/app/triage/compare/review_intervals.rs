//! Timelines are ordinal within each report. Only numeric readings, static
//! labels and source line numbers belong in an additional attachment.
use super::*;

fn reading(data: &Intervals<'_>, number: usize) -> String {
    if number > data.reported() {
        return OUTSIDE_INTERVALS.into();
    }
    let (value, line) = match data {
        Intervals::Process(series) => {
            let Ok(i) = series
                .observations
                .binary_search_by_key(&number, |row| row.interval)
            else {
                return unobserved(data).into();
            };
            let row = &series.observations[i];
            (format!("{:.1}%", row.cpu_percent), row.stdout_line)
        }
        Intervals::Metric(series) => {
            let Ok(i) = series
                .observations
                .binary_search_by_key(&number, |row| row.interval)
            else {
                return unobserved(data).into();
            };
            let row = &series.observations[i];
            (series.value_label(row.value), row.stdout_line)
        }
    };
    format!("{value} (stdout line {line})")
}

pub(super) fn coverage(data: &Intervals<'_>, side: &str) -> String {
    match data {
        Intervals::Process(series) => series.coverage_label(side),
        Intervals::Metric(series) => {
            // The chart label includes a resource name and the full mean.
            // A one-interval attachment must not include either.
            let qualifier = if series.complete {
                ""
            } else {
                " · Incomplete probe"
            };
            format!(
                "{side} · {} of {} intervals observed{qualifier}",
                series.observations.len(),
                series.reported
            )
        }
    }
}

pub(super) fn resource_note(before: &Intervals<'_>, after: &Intervals<'_>) -> &'static str {
    if let (Intervals::Metric(a), Intervals::Metric(b)) = (before, after)
        && let (Some(x), Some(y)) = (&a.subject, &b.subject)
        && x != y
    {
        " · Peaks belong to different resources"
    } else {
        ""
    }
}

pub(super) fn line(probe: &str, n: usize, before: &Intervals<'_>, after: &Intervals<'_>) -> String {
    let label = match before {
        Intervals::Process(_) => String::new(),
        Intervals::Metric(series) => {
            let title = interval_title(series.metric);
            format!(" · {}", title.strip_suffix(" by interval").unwrap_or(title))
        }
    };
    format!(
        "{probe} interval {n}{label} · Before {} · After {}",
        reading(before, n),
        reading(after, n)
    )
}

pub(super) fn append(
    source: &mut Source,
    text: &mut String,
    index: usize,
    probe: &str,
    [before, after]: [Intervals<'_>; 2],
    selected: Option<usize>,
) {
    if matches!(before, Intervals::Process(_)) {
        text.push_str("Selected process · pidstat interval peaks by command and UID\nEach reading is the highest single PID for this group in the interval.\n");
    } else {
        let _ = writeln!(
            text,
            "Selected measurement · {probe}{}",
            resource_note(&before, &after)
        );
    }
    let _ = writeln!(
        text,
        "{}\n{}",
        coverage(&before, "Before"),
        coverage(&after, "After")
    );
    text.push_str("Interval numbers follow collection order within each run. Clock times can differ. Missing observations are unknown.\n");
    let count = before.reported().max(after.reported());
    let mut range = 1..=count;
    if let Some(n) = selected.filter(|n| range.contains(n)) {
        let _ = writeln!(text, "Only interval {n} selected");
        range = n..=n;
    }
    for n in range {
        if !source.append(text, index, Some(n), &line(probe, n, &before, &after)) {
            let _ = writeln!(
                text,
                "[Additional interval readings omitted from this preview]"
            );
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::triage_comparison::ProcessInterval;

    fn readings() -> [Intervals<'static>; 2] {
        [
            ProcessIntervals {
                reported: 2,
                complete: false,
                observations: vec![ProcessInterval {
                    interval: 2,
                    pid: 999,
                    recorded_clock: String::new(),
                    local_time: None,
                    cpu_percent: 0.,
                    stdout_line: 88,
                    text: "hidden process",
                }],
            },
            ProcessIntervals {
                reported: 1,
                complete: true,
                observations: vec![],
            },
        ]
        .map(Intervals::Process)
    }

    #[test]
    fn intervals_do_not_fill_gaps_with_zero_or_disclose_other_pids() {
        let visit = Arc::new(());
        let mut source = Source::new(&visit, false, Scope::Processes);
        let mut text = String::new();
        append(&mut source, &mut text, 7, "pidstat", readings(), Some(2));
        assert!(text.contains("1 of 2 reported intervals · Incomplete probe"));
        assert!(text.contains("[triage:1] pidstat interval 2 · Before 0.0% (stdout line 88) · After Outside reported intervals"));
        assert!(
            !text.contains("pidstat interval 1")
                && !text.contains("999")
                && !text.contains("hidden")
        );
        let mut text = String::new();
        append(&mut source, &mut text, 7, "pidstat", readings(), None);
        assert!(
            text.contains("interval 1 · Before Process not observed · After Process not observed")
        );
        assert!(text.contains("interval 2 · Before 0.0%"));
    }

    #[test]
    fn selected_resource_interval_omits_names_other_intervals_and_raw_text() {
        use w11term::triage_comparison::{MetricInterval, MetricIntervals};
        let series = |name: &str, value: f64| {
            Intervals::Metric(MetricIntervals {
                metric: TriageMetric::DeviceBusy,
                unit: "%",
                subject: Some(name.to_owned()),
                reported: 3,
                complete: true,
                mean: Some(13.13),
                observations: vec![MetricInterval {
                    interval: 2,
                    value,
                    stdout_line: 4,
                    text: "private-volume 3 20",
                    peak: false,
                }],
            })
        };
        let left = series("private-volume", 0.0);
        let right = series("private-device", 20.0);
        assert_eq!(reading(&left, 1), "No valid reading");
        assert_eq!(reading(&right, 4), OUTSIDE_INTERVALS);
        let mut source = Source::new(&Arc::new(()), false, Scope::Summary);
        let mut text = String::new();
        append(&mut source, &mut text, 9, "iostat", [left, right], Some(2));
        assert!(text.contains("Peaks belong to different resources"));
        assert!(text.contains("[triage:1] iostat interval 2 · Device busy time · Before 0.0% (stdout line 4) · After 20.0% (stdout line 4)"));
        assert!(text.contains("1 of 3 intervals observed"));
        for hidden in ["private", "interval 1", "interval 3", "Mean", "13.1"] {
            assert!(!text.contains(hidden));
        }
    }
}
