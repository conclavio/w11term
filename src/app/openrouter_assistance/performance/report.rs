//! Allocate one editable request across the report. Keep original sample IDs
//! and row numbers so citations still lead back to the saved evidence.
use super::*;

pub(in crate::app::openrouter_assistance) fn preview(
    report: &TriageReport,
    selected: Option<usize>,
) -> String {
    let mut text = String::from(
        "Linux performance report\nNumbered excerpts from all checks with output. Gaps indicate omitted rows.\n\nChecks and their outcomes\n",
    );
    let mut streams = Vec::new();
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
                streams.push((streams.len(), &sample.id, name, output, weight));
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
        let _ = writeln!(
            text,
            "{}: {} · {} · Exit {exit}{empty}",
            sample.id,
            field(&probe.command, 100),
            status_label(sample.status),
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

    // Finish short streams first. Unused space (e.g. uptime and free) goes
    // back into the pool for larger samples, independent of collection order.
    let mut excerpts = vec![String::new(); streams.len()];
    streams.sort_by_key(|(_, _, _, output, weight)| output.text.len() / weight);
    let mut remaining = openrouter::MAX_INPUT.saturating_sub(text.len());
    let mut weight_left: usize = streams.iter().map(|s| s.4).sum();
    for (index, id, name, output, weight) in streams {
        let budget = remaining * weight / weight_left;
        weight_left -= weight;
        let excerpt = &mut excerpts[index];
        let _ = writeln!(excerpt, "\n{id} {name} excerpt");
        if output.at_byte_limit {
            excerpt.push_str("[Capture byte limit reached]\n");
        }
        let stdout = name == "stdout";
        let mut priority = Vec::new();
        if stdout {
            priority.extend(
                report
                    .findings
                    .iter()
                    .filter(|f| f.sample_id == *id)
                    .filter_map(|f| f.stdout_line),
            );
            if id == "pidstat" {
                let mut busy: Vec<_> = report.pidstat_rows().filter(|row| row.cpu > 0.0).collect();
                busy.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
                priority.extend(busy.iter().take(8).map(|row| row.line));
            }
        }
        append_rows(
            excerpt,
            if stdout { id } else { name },
            &output.text,
            &priority,
            budget,
        );
        remaining -= excerpt.len();
    }
    for excerpt in excerpts {
        text.push_str(&excerpt);
    }
    text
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

fn append_rows(text: &mut String, id: &str, source: &str, priority: &[usize], budget: usize) {
    const OMITTED: &str = "[Some rows omitted]\n";
    let limit = budget.saturating_sub(OMITTED.len());
    let row_limit = (limit.saturating_sub(text.len()) / 3).clamp(64, 512);
    let mut rows: Vec<_> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .collect();
    // Prefer the first column headers, the rows behind local findings and
    // aggregates. Keep recent kernel messages and first (busiest) top rows.
    rows.sort_by_cached_key(|&(index, row)| {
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
        } else if index < 4 || (id == "top" && index < 10) || (id == "iostat" && index < 9) {
            0
        } else if let Some(pos) = priority.iter().position(|&n| n == index + 1) {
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
                usize::MAX - index
            } else {
                index
            },
        )
    });
    let mut available = limit.saturating_sub(text.len());
    let mut chosen = Vec::new();
    let mut omitted = false;
    for (index, row) in rows {
        if available < 5 {
            omitted = true;
            break;
        }
        let safe = display_safe(clip(row, row_limit)).replace('\r', "\\r");
        let body = clip(&safe, row_limit);
        let suffix = if row.len() > row_limit || body.len() < safe.len() {
            " […]"
        } else {
            ""
        };
        let line = format!("{}: {body}{suffix}\n", index + 1);
        if line.len() > available {
            omitted = true;
            continue;
        }
        available -= line.len();
        chosen.push((index, line));
    }
    chosen.sort_unstable_by_key(|(index, _)| *index);
    for (_, line) in chosen {
        text.push_str(&line);
    }
    if omitted {
        text.push_str(OMITTED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let text = preview(&report, Some(0));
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
        let text = preview(&report, Some(0));
        assert!(text.len() <= openrouter::MAX_INPUT);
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
    }
}
