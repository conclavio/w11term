//! A pidstat interval is ordinal within its own report. Distinguish gaps from
//! unreported intervals and real zero CPU readings.
use super::*;

pub(super) fn reading(data: &ProcessIntervals<'_>, number: usize) -> String {
    if number > data.reported {
        return OUTSIDE_INTERVALS.into();
    }
    let Ok(index) = data
        .observations
        .binary_search_by_key(&number, |item| item.interval)
    else {
        return NOT_OBSERVED.into();
    };
    let item = &data.observations[index];
    format!(
        "{:.1}% (stdout line {})",
        item.cpu_percent, item.stdout_line
    )
}

pub(super) fn append(
    source: &mut Source,
    text: &mut String,
    index: usize,
    [before, after]: [ProcessIntervals<'_>; 2],
    selected: Option<usize>,
) {
    let _ = writeln!(
        text,
        "Selected process · pidstat interval peaks by command and UID"
    );
    let _ = writeln!(
        text,
        "{}\n{}",
        before.coverage_label("Before"),
        after.coverage_label("After")
    );
    text.push_str("Each reading is the highest single PID for this group in the interval. Ordinals are local to each run, not aligned clock times. Missing observations are unknown.\n");
    let count = before.reported.max(after.reported);
    let mut range = 1..=count;
    if let Some(n) = selected.filter(|n| range.contains(n)) {
        let _ = writeln!(text, "Only interval {n} selected");
        range = n..=n;
    }
    for n in range {
        let line = format!(
            "pidstat interval {n} · Before {} · After {}",
            reading(&before, n),
            reading(&after, n)
        );
        if !source.append(text, index, Some(n), &line) {
            let _ = writeln!(
                text,
                "[Intervals {n} through {count} omitted from this preview]"
            );
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::triage_comparison::ProcessInterval;

    fn readings() -> [ProcessIntervals<'static>; 2] {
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
    }

    #[test]
    fn intervals_do_not_fill_gaps_with_zero_or_disclose_other_pids() {
        let visit = Arc::new(());
        let mut source = Source::new(&visit, false, Scope::Processes);
        let mut text = String::new();
        append(&mut source, &mut text, 7, readings(), Some(2));
        assert!(text.contains("1 of 2 reported intervals · Incomplete probe"));
        assert!(text.contains("[triage:1] pidstat interval 2 · Before 0.0% (stdout line 88) · After Outside reported intervals"));
        assert!(
            !text.contains("pidstat interval 1")
                && !text.contains("999")
                && !text.contains("hidden")
        );
        let mut text = String::new();
        append(&mut source, &mut text, 7, readings(), None);
        assert!(
            text.contains("interval 1 · Before Process not observed · After Process not observed")
        );
        assert!(text.contains("interval 2 · Before 0.0%"));
    }
}
