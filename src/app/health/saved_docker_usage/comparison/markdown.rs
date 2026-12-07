use super::*;
use std::io::{self, Write};
use w11term::diagnostic_text::{markdown_literal, safe_text, ssh_endpoint};

pub(in crate::app::health::saved_docker_usage) fn write_markdown(
    mut out: impl Write,
    loaded: &Loaded,
    selection: Selection<'_>,
) -> io::Result<()> {
    let before = &loaded.before;
    let after = loaded
        .after
        .as_ref()
        .ok_or_else(|| io::Error::other("Choose two Docker usage snapshots to compare"))?;
    let mut changes = before
        .report
        .compare(&after.report)
        .map_err(io::Error::other)?;
    let total = changes.len();
    select_changes(&mut changes, selection);

    let endpoint = &before.report.endpoint;
    let endpoint = literal(&ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port));
    writeln!(out, "# Docker usage snapshot comparison\n")?;
    writeln!(out, "- **SSH endpoint** {endpoint}")?;
    writeln!(out, "- **Sort** {}", sort_label(selection.sort))?;
    if !selection.query.trim().is_empty() {
        writeln!(out, "- **Container filter** {}", literal(selection.query))?;
    }
    let mode = if selection.changes_only {
        CHANGES_ONLY
    } else {
        "All containers"
    };
    writeln!(out, "- **Rows** {} of {total} · {mode}", changes.len())?;
    if before.report.scope != after.report.scope {
        writeln!(out, "- Capture scopes differ")?;
    }
    write_snapshot(&mut out, "Before", before)?;
    write_snapshot(&mut out, "After", after)?;

    writeln!(out, "\n## Container changes")?;
    for change in &changes {
        write_change(&mut out, change)?;
    }
    if changes.is_empty() {
        writeln!(out, "\nNo rows match the selected view.")?;
    }
    Ok(())
}

fn write_snapshot(mut out: impl Write, label: &str, snapshot: &Snapshot) -> io::Result<()> {
    let source = snapshot
        .path
        .file_name()
        .unwrap_or(snapshot.path.as_os_str())
        .to_string_lossy();
    let time_label = if snapshot.report.stale {
        "Stale sample"
    } else {
        "Sampled"
    };
    writeln!(out, "\n### {label}\n")?;
    writeln!(out, "- **Snapshot** {}", literal(&source))?;
    writeln!(out, "- **{time_label}** {}", snapshot.captured())?;
    writeln!(out, "- **Scope** {}", literal(&capture_scope(snapshot)))?;
    if !snapshot.report.scope.filter.is_empty() {
        writeln!(
            out,
            "- **Capture filter** {}",
            literal(&snapshot.report.scope.filter)
        )?;
    }
    writeln!(
        out,
        "- **Usage reported** {} of {} containers",
        snapshot.report.reported_containers,
        snapshot.report.containers.len()
    )
}

fn write_change(mut out: impl Write, change: &Change<'_>) -> io::Result<()> {
    writeln!(out, "\n### {}\n", literal(&change_name(change)))?;
    writeln!(out, "- **Container ID** {}", literal(&change.row().id))?;
    for (label, row) in [("Before", change.before()), ("After", change.after())] {
        match row {
            None => writeln!(out, "- **{label}** Absent from snapshot")?,
            Some(row) if row.usage.is_none() => writeln!(out, "- **{label}** No usage reported")?,
            Some(_) => (),
        }
    }
    writeln!(out, "\n| Metric | Before | After | Change |")?;
    writeln!(out, "| --- | ---: | ---: | ---: |")?;
    for (metric, label) in Sort::OPTIONS {
        let delta = match metric {
            Sort::Cpu | Sort::MemoryLimit => format_change(change, metric, percentage_points),
            Sort::Memory => format_change(change, metric, memory_bytes),
        };
        writeln!(
            out,
            "| {label} | {} | {} | {delta} |",
            metric_value(change.before(), metric),
            metric_value(change.after(), metric),
        )?;
    }
    Ok(())
}

fn metric_value(row: Option<&Row>, metric: Sort) -> String {
    row.and_then(|row| row.usage.as_ref())
        .and_then(|reading| metric.saved_value(reading))
        .map_or_else(
            || "Unavailable".into(),
            |value| match metric {
                Sort::Cpu | Sort::MemoryLimit => format_percent(value),
                Sort::Memory => memory_bytes(value),
            },
        )
}

fn memory_bytes(value: u64) -> String {
    format!("{value} B")
}

fn literal(text: &str) -> String {
    markdown_literal(&safe_text(text))
}
