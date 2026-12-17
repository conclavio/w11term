//! Allocate one editable request across the report. Keep original sample IDs
//! and row numbers so citations still lead back to the saved evidence.
use super::*;

struct Stream<'a> {
    index: usize,
    id: &'a str,
    stdout: bool,
    weight: usize,
    source: String,
    bytes: usize,
}

pub(in crate::app::openrouter_assistance) fn build(
    report: &TriageReport,
    selected: Option<usize>,
    limit: openrouter::InputLimit,
) -> (String, usize) {
    let mut text = String::from(
        "Linux performance report\nNumbered excerpts from all checks with output. Gaps indicate omitted rows.\nTimes are command windows in milliseconds from collection start. Overlap does not establish simultaneous peaks.\n",
    );
    if report.collection.stopped_by_user {
        text.push_str("Collection stopped by the user. Some checks may be incomplete.\n");
    }
    text.push_str("\nChecks and their outcomes\n");
    let mut streams = Vec::new();
    let mut excerpts = Vec::new();
    let process_interval = report.process_interval();
    for (index, (probe, sample)) in report
        .target
        .probes
        .iter()
        .zip(&report.collection.samples)
        .enumerate()
    {
        let before = streams.len();
        for (name, output) in [("stdout", &sample.stdout), ("stderr", &sample.stderr)] {
            if !output.text.is_empty() || output.at_byte_limit {
                // Prefer measurements, but always reserve space for diagnostics.
                let weight = if name == "stderr" {
                    1
                } else if Some(index) == selected {
                    3
                } else {
                    2
                };
                let mut heading = excerpt_heading(&sample.id, name, sample.fallback_source());
                if output.at_byte_limit {
                    heading.push_str("[Capture byte limit reached]\n");
                }
                // Count the actual UTF-8 bytes sent, including escaped controls,
                // original line numbers and separators. No per-line allocation.
                let source = display_safe(&output.text)
                    .replace("\r\n", "\n")
                    .replace('\r', "\\r");
                let bytes = numbered(&source).map(|(n, row)| cost(n, row.len())).sum();
                streams.push(Stream {
                    index: excerpts.len(),
                    id: &sample.id,
                    stdout: name == "stdout",
                    weight,
                    source,
                    bytes,
                });
                excerpts.push(heading);
            }
        }
        let empty = if before == streams.len() {
            " · no output captured"
        } else {
            ""
        };
        let exit = sample
            .exit_status
            .map_or_else(|| "unavailable".into(), |n| n.to_string());
        let fallback = sample.fallback_source().map_or_else(String::new, |source| {
            format!(" · stdout from {source} fallback")
        });
        let _ = writeln!(
            text,
            "{}: {} · {} · Exit {exit}{empty}{fallback} · {}",
            sample.id,
            field(&probe.command, 100),
            status_label(sample.status),
            timing(report, index),
        );
    }
    text.push_str("\nLocally observed findings\n");
    for (index, finding) in report.findings.iter().enumerate() {
        let reference = finding
            .stdout_line
            .map_or_else(String::new, |line| format!(" line {line}"));
        let row = format!(
            "{}{reference}: {} · {}\n",
            finding.sample_id,
            field(&finding.label, 100),
            field(&finding.value, 180)
        );
        if index == 40 || text.len() + row.len() > 3200 {
            text.push_str("[Further findings omitted]\n");
            break;
        }
        text.push_str(&row);
    }

    // Reserve all headings, then finish the cheapest streams per unit of
    // weight first. Exact ratios ensure no clipping if all numbered rows fit.
    let headings: usize = excerpts.iter().map(String::len).sum();
    let full_bytes = text.len() + headings + streams.iter().map(|s| s.bytes).sum::<usize>();
    // A validated report has ten known probes, at most 20 headings and
    // about 3.2 KiB of findings. Even 16 KiB leaves room for every stream.
    let mut remaining = limit.bytes().saturating_sub(text.len() + headings);
    streams.sort_by(|a, b| (a.bytes * b.weight).cmp(&(b.bytes * a.weight)));
    let mut weight_left: usize = streams.iter().map(|s| s.weight).sum();
    for stream in streams {
        let budget = remaining * stream.weight / weight_left;
        weight_left -= stream.weight;
        let excerpt = &mut excerpts[stream.index];
        let header = excerpt.len();
        if stream.bytes <= budget {
            for (n, row) in numbered(&stream.source) {
                let _ = writeln!(excerpt, "{n}: {row}");
            }
            remaining -= stream.bytes;
            continue;
        }

        let mut priority = Vec::new();
        let mut header_rows = 4;
        if stream.stdout {
            if stream.id == "pidstat" {
                if let Some(interval) = &process_interval {
                    // Only the first row supplies units. The busiest matched
                    // processes can occur anywhere in the original PID order.
                    header_rows = 1;
                    priority.extend(interval.processes.iter().take(5).map(|row| row.line));
                } else {
                    let mut busy: Vec<_> =
                        report.pidstat_rows().filter(|row| row.cpu > 0.0).collect();
                    busy.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
                    priority.extend(busy.iter().take(8).map(|row| row.line));
                }
            }
            priority.extend(
                report
                    .findings
                    .iter()
                    .filter(|f| f.sample_id == stream.id)
                    .flat_map(|f| f.evidence_lines()),
            );
        }
        append_rows(
            excerpt,
            if stream.stdout { stream.id } else { "stderr" },
            &stream.source,
            header_rows,
            &priority,
            budget,
        );
        remaining -= excerpt.len() - header;
    }
    for excerpt in excerpts {
        text.push_str(&excerpt);
    }
    (text, full_bytes)
}

// Metadata comes from saved reports too. It must not create extra sections.
fn field(text: &str, limit: usize) -> String {
    let safe = display_safe(text).replace(['\r', '\n'], " ");
    if safe.len() <= limit {
        safe
    } else {
        format!("{} […]", clip(&safe, limit))
    }
}

fn numbered(source: &str) -> impl Iterator<Item = (usize, &str)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, row)| (index + 1, row))
}

fn cost(number: usize, body: usize) -> usize {
    // Decimal line number, ": ", body and newline.
    number.ilog10() as usize + 1 + 3 + body
}

fn append_rows(
    text: &mut String,
    id: &str,
    source: &str,
    header_rows: usize,
    priority: &[usize],
    budget: usize,
) {
    const OMITTED: &str = "[Some rows omitted]\n";
    const CLIPPED: &str = " […]";
    let mut rows: Vec<_> = numbered(source).collect();
    // Prefer the first column headers, the rows behind local findings and
    // aggregates. Keep recent kernel messages and first (busiest) top rows.
    rows.sort_by_cached_key(|&(number, row)| {
        let rank = if id == "dmesg" {
            let msg = row.to_ascii_lowercase();
            if ["warn", "error", "fail", "oom", "blocked for", "timeout"]
                .iter()
                .any(|word| msg.contains(word))
            {
                0
            } else {
                1
            }
        } else if number <= header_rows
            || (id == "top" && number <= 10)
            || (id == "iostat" && number <= 9)
        {
            0
        } else if let Some(pos) = priority.iter().position(|&n| n == number) {
            1 + pos.min(20)
        } else if row.starts_with("Average:")
            || row.split_ascii_whitespace().take(3).any(|s| s == "all")
        {
            22
        } else {
            23
        };
        (
            rank,
            if id == "dmesg" {
                usize::MAX - number
            } else {
                number
            },
        )
    });
    // When the stream is too large, avoid letting one long command line
    // displace all the other measurements. Return any spare bytes to the
    // highest priority clipped rows before restoring source order.
    let mut available = budget.saturating_sub(OMITTED.len());
    let share = (available / 3).max(64);
    let mut chosen = Vec::new();
    let count = rows.len();
    for (number, row) in rows {
        if available < 5 {
            break;
        }
        let width = row.len().min(share);
        let bytes = cost(number, width);
        if bytes <= available {
            available -= bytes;
            chosen.push((number, row, width));
        }
    }
    let omitted = chosen.len() < count;
    if !omitted {
        available += OMITTED.len();
    }
    for (_, row, width) in &mut chosen {
        let extra = (row.len() - *width).min(available);
        *width += extra;
        available -= extra;
    }
    chosen.sort_unstable_by_key(|&(number, _, _)| number);
    for (number, row, width) in chosen {
        if width == row.len() {
            let _ = writeln!(text, "{number}: {row}");
        } else {
            let body = clip(row, width - CLIPPED.len());
            let _ = writeln!(text, "{number}: {body}{CLIPPED}");
        }
    }
    if omitted {
        text.push_str(OMITTED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(
        report: &TriageReport,
        selected: Option<usize>,
        limit: openrouter::InputLimit,
    ) -> String {
        build(report, selected, limit).0
    }

    #[test]
    fn paired_counters_keep_the_failed_check_and_label_only_the_substitute_stream() {
        let mut saved = serde_json::to_value(super::super::tests::report().as_ref()).unwrap();
        saved["target"]["probes"][3]["fallback_source"] = "/proc/stat".into();
        saved["collection"]["finished_unix_ms"] = 3000.into();
        saved["collection"]["samples"][3] = serde_json::json!({
            "id": "mpstat", "status": "missing", "exit_status": 127,
            "started_unix_ms": 1000, "finished_unix_ms": 3000,
            "fallback_source": "/proc/stat",
            "stdout": {
                "text": "cpu 1 0 0 1 0 0 0 0 0 0\ncpu0 1 0 0 1 0 0 0 0 0 0\ncpu 4 0 0 2 0 0 0 0 0 0\ncpu0 4 0 0 2 0 0 0 0 0 0\n",
                "at_byte_limit": false
            },
            "stderr": {"text": "mpstat unavailable", "at_byte_limit": false}
        });
        let report: TriageReport = serde_json::from_value(saved.clone()).unwrap();
        let full = preview(&report, Some(3), openrouter::InputLimit::CHOICES[0]);
        let selected = excerpt(&report, 3, Some(Focus::Stdout(3)), 4096).unwrap();
        assert!(full.contains("Utility missing · Exit 127 · stdout from /proc/stat fallback"));
        for text in [full, selected] {
            assert!(text.contains("mpstat stdout excerpt\n[Fallback stdout · Two /proc/stat snapshots about 2 seconds apart]\n1: cpu 1"));
            assert!(text.contains("3: cpu 4"));
            assert!(text.contains("mpstat stderr excerpt\n1: mpstat unavailable"));
        }

        // A plan can support fallback reads without producing substitute data.
        saved["collection"]["samples"][3]["fallback_source"] = serde_json::Value::Null;
        let original: TriageReport = serde_json::from_value(saved).unwrap();
        let text = preview(&original, Some(3), openrouter::InputLimit::default());
        assert!(!text.contains("/proc/stat"));
        assert!(text.contains("mpstat stdout excerpt\n1: cpu 1"));
    }

    #[test]
    fn shortened_process_interval_keeps_units_and_the_late_busy_row() {
        let mut saved = serde_json::to_value(super::super::tests::report().as_ref()).unwrap();
        let mut output = String::from("proc-cpu-v1\t100\t310.00\t312.00\t420\n");
        for pid in 100..500 {
            let _ = writeln!(output, "{pid}\t123\t0\t0\t1\t0\thelper");
        }
        output.push_str("77\t2000\t80\t10\t300\t40\trender worker\n");
        saved["target"]["probes"][4]["fallback_source"] = "/proc/PID/stat".into();
        saved["collection"]["finished_unix_ms"] = 3000.into();
        saved["collection"]["samples"][4] = serde_json::json!({
            "id": "pidstat", "status": "missing", "exit_status": 127,
            "started_unix_ms": 1000, "finished_unix_ms": 3000,
            "fallback_source": "/proc/PID/stat",
            "stdout": {"text": output, "at_byte_limit": false},
            "stderr": {"text": "pidstat unavailable", "at_byte_limit": false}
        });
        let report: TriageReport = serde_json::from_value(saved).unwrap();
        let small = openrouter::InputLimit::CHOICES[0];
        let (draft, full) = build(&report, Some(2), small);
        assert!(draft.len() <= small.bytes() && full > small.bytes());
        assert!(draft.contains("Utility missing · Exit 127 · stdout from /proc/PID/stat fallback"));
        assert!(draft.contains("pidstat stderr excerpt\n1: pidstat unavailable"));
        let (_, rows) = draft.split_once("pidstat stdout excerpt\n").unwrap();
        let (rows, _) = rows.split_once("\npidstat stderr excerpt").unwrap();
        assert!(rows.contains("ticks/s"));
        assert!(rows.contains("1: proc-cpu-v1\t100\t310.00\t312.00\t420"));
        assert!(rows.contains("402: 77\t2000\t80\t10\t300\t40\trender worker"));
        assert!(rows.contains("[Some rows omitted]"));
        let complete = preview(&report, None, openrouter::InputLimit::default());
        assert_eq!(full, complete.len());
    }

    #[test]
    fn time_windows_are_relative_to_the_same_capture_and_never_guess_a_finish() {
        let mut report = super::super::tests::report();
        let base = 1_801_234_567_890;
        let capture = &mut Arc::get_mut(&mut report).unwrap().collection;
        capture.started_unix_ms = base;
        capture.finished_unix_ms = base + 5100;
        capture.stopped_by_user = true;
        for (index, (start, end)) in [
            (Some(base), Some(base + 17)),
            (Some(base + 15), None),
            (Some(base + 12), Some(base + 5001)),
            (Some(base - 1), Some(base)),
            (Some(base + 2), Some(base + 1)),
            (Some(base + 2), Some(base + 5101)),
        ]
        .into_iter()
        .enumerate()
        {
            capture.samples[index].started_unix_ms = start;
            capture.samples[index].finished_unix_ms = end;
        }
        let text = preview(&report, None, openrouter::InputLimit::CHOICES[0]);
        assert!(text.contains("Collection stopped by the user"));
        for word in [
            "Ran +0 to +17 ms",
            "Started +15 ms · Finish unrecorded",
            "Ran +12 to +5001 ms",
        ] {
            assert!(text.contains(word));
        }
        assert_eq!(text.matches("Timing unavailable").count(), 7);
        let excerpt = excerpt(&report, 2, None, 16 * 1024).unwrap();
        assert!(excerpt.contains("Ran +12 to +5001 ms"));
        assert!(!text.contains("1801234567") && !excerpt.contains("1801234567"));
        let capture = &mut Arc::get_mut(&mut report).unwrap().collection;
        capture.finished_unix_ms = base - 1;
        assert_eq!(timing(&report, 0), "Timing unavailable");
        let capture = &mut Arc::get_mut(&mut report).unwrap().collection;
        capture.finished_unix_ms = u64::MAX;
        assert_eq!(timing(&report, 0), "Timing unavailable");
    }

    #[test]
    fn report_with_uptime_selected_includes_unparsed_measurements_and_errors() {
        let mut report = super::super::tests::report();
        let samples = &mut Arc::get_mut(&mut report).unwrap().collection.samples;
        for sample in samples.iter_mut() {
            sample.stdout.at_byte_limit = false;
            sample.stdout.text = format!("reading from {}", sample.id);
            sample.stderr.text.clear();
        }
        samples[1].stdout.text.clear();
        samples[1].stderr.text = "Operation not permitted".into();
        samples[5].stdout.text = "vendor-specific disk table\n\nnvme0n1 7.5 22.1".into();
        samples[6].stdout.text.clear();
        let text = preview(&report, Some(0), openrouter::InputLimit::default());
        assert!(text.contains("dmesg stderr excerpt\n1: Operation not permitted"));
        assert!(
            text.contains(
                "iostat stdout excerpt\n1: vendor-specific disk table\n3: nvme0n1 7.5 22.1"
            )
        );
        assert!(text.contains("no output captured"));
        assert!(text.contains("top stdout excerpt\n1: reading from top"));
        assert!(
            !text.contains("private-host")
                && !text.contains("private-user")
                && !text.contains("private key")
        );
    }

    #[test]
    fn long_streams_share_one_preview_and_preserve_original_hot_rows() {
        let mut report = super::super::tests::report();
        let samples = &mut Arc::get_mut(&mut report).unwrap().collection.samples;
        for sample in samples.iter_mut() {
            sample.stdout.text = format!(
                "columns\n{}\n{}",
                "雪".repeat(300),
                "ordinary reading\n".repeat(600)
            );
            sample.stderr.text = "partial output\n".repeat(1024);
        }
        samples[1].stdout.text.push_str("late kernel warning\n");
        samples[4].stdout.text = format!(
            "08:59:58 UID PID %CPU Command\n{}09:00:01 0 777 98.0 renderer\n",
            "08:59:59 0 77 1.0 worker\n".repeat(400)
        );
        samples[9].stdout.text =
            "PID CPU COMMAND\n1 99% worker\u{202e}\rhidden\n".to_string() + &"idle\n".repeat(2000);
        let small = openrouter::InputLimit::CHOICES[0];
        let text = preview(&report, Some(0), small);
        assert!(text.len() <= small.bytes());
        for sample in &report.collection.samples {
            let heading = format!(
                "{} stdout excerpt\n[Capture byte limit reached]\n",
                sample.id
            );
            let (_, rows) = text
                .split_once(&heading)
                .expect("each capture is represented");
            if sample.id == "dmesg" {
                // Kernel messages have no tabular header. Prefer recent warnings.
                assert!(
                    rows.split("\n\n")
                        .next()
                        .unwrap()
                        .contains("603: late kernel warning")
                );
            } else {
                assert!(
                    rows.starts_with("1: "),
                    "missing first row of {}",
                    sample.id
                );
            }
            assert!(text.contains(&format!("{} stderr excerpt\n1: partial output", sample.id)));
        }
        assert!(text.contains("402: 09:00:01 0 777 98.0 renderer"));
        assert!(text.contains("雪 […]") && text.contains("[Some rows omitted]"));
        assert!(text.contains(r"worker\u{202e}\rhidden"));
        assert!(!text.contains(['\u{202e}', '\r']));

        let full_row = format!("2: {}\n", "雪".repeat(300));
        let default = preview(&report, Some(0), openrouter::InputLimit::default());
        assert!(default.contains(&full_row) && default.contains("[Some rows omitted]"));
        let mut previous = 0;
        for limit in openrouter::InputLimit::CHOICES {
            let draft = preview(&report, None, limit);
            assert!((previous..=limit.bytes()).contains(&draft.len()));
            previous = draft.len();
            if limit.bytes() > openrouter::MAX_INPUT {
                assert!(!draft.contains("[Some rows omitted]") && !draft.contains(" […]"));
                assert_eq!(draft.matches("1024: partial output\n").count(), 10);
                assert_eq!(draft.matches("[Capture byte limit reached]").count(), 10);
                assert_eq!(draft.matches(&full_row).count(), 8);
            }
        }
    }

    #[test]
    fn exact_fit_counts_numbering_and_escapes_before_dividing_the_budget() {
        let mut report = super::super::tests::report();
        let small = openrouter::InputLimit::CHOICES[0];
        let samples = &mut Arc::get_mut(&mut report).unwrap().collection.samples;
        // A short raw stream can have the highest formatted cost. Sorting
        // on raw bytes would shorten it even though everything fits.
        samples[0].stdout.text = "\u{1b}\n".repeat(900);
        samples[2].stdout.text = "\r\n  \r\n雪".to_owned() + &"z".repeat(2000);
        let seed = preview(&report, None, openrouter::InputLimit::default());
        let fill = "x".repeat(small.bytes() - seed.len());
        Arc::get_mut(&mut report).unwrap().collection.samples[2]
            .stdout
            .text
            .push_str(&fill);
        let (exact, size) = build(&report, None, small);
        assert_eq!(size, small.bytes());
        assert_eq!(exact.len(), small.bytes());
        assert_eq!(
            exact,
            preview(&report, None, openrouter::InputLimit::default())
        );
        assert!(exact.contains("900: \\u{1b}\n"));
        assert!(exact.contains(&format!("3: 雪{}{}\n", "z".repeat(2000), fill)));
        assert!(!exact.contains(" […]") && !exact.contains("[Some rows omitted]"));
    }

    #[test]
    fn a_single_oversized_row_uses_the_available_room_and_marks_the_cut() {
        let mut report = super::super::tests::report();
        let samples = &mut Arc::get_mut(&mut report).unwrap().collection.samples;
        samples[2].stdout.text = "雪".repeat(8000);
        let small = openrouter::InputLimit::CHOICES[0];
        let (text, size) = build(&report, None, small);
        assert!(text.len() <= small.bytes() && text.len() + 3 > small.bytes());
        assert!(text.contains("雪 […]\n") && !text.contains("[Some rows omitted]"));
        let full = preview(&report, None, openrouter::InputLimit::default());
        assert_eq!(size, full.len());
        assert!(full.contains(&format!("1: {}\n", "雪".repeat(8000))));
        assert!(!full.contains(" […]"));
    }
}
