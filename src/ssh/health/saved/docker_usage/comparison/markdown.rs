use super::{Change, Report, Row, Selection, Sort, format_points};
use crate::{
    diagnostic_text::{markdown_literal, safe_text, ssh_endpoint},
    ssh::health::saved::{docker_usage::format_percent, history::format_sample_time},
};
use std::{
    io::{self, Write},
    path::Path,
};

impl Report {
    pub fn write_comparison_markdown(
        &self,
        after: &Self,
        [before_path, after_path]: [&Path; 2],
        selection: Selection<'_>,
        mut out: impl Write,
    ) -> io::Result<()> {
        let mut changes = self.compare(after).map_err(io::Error::other)?;
        let total = changes.len();
        selection.apply(&mut changes);

        let endpoint = &self.endpoint;
        let endpoint = literal(&ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port));
        writeln!(out, "# Docker usage snapshot comparison\n")?;
        writeln!(out, "- **SSH endpoint** {endpoint}")?;
        writeln!(out, "- **Sort** {}", selection.sort.comparison_label())?;
        if !selection.query.trim().is_empty() {
            writeln!(out, "- **Container filter** {}", literal(selection.query))?;
        }
        let mode = if selection.changes_only {
            "Changes only"
        } else {
            "All containers"
        };
        writeln!(out, "- **Rows** {} of {total} · {mode}", changes.len())?;
        if self.scope != after.scope {
            writeln!(out, "- Capture scopes differ")?;
        }
        write_snapshot(&mut out, "Before", before_path, self)?;
        write_snapshot(&mut out, "After", after_path, after)?;

        writeln!(out, "\n## Container changes")?;
        for change in &changes {
            write_change(&mut out, change)?;
        }
        if changes.is_empty() {
            writeln!(out, "\nNo rows match the selected view.")?;
        }
        Ok(())
    }
}

fn write_snapshot(
    mut out: impl Write,
    label: &str,
    path: &Path,
    snapshot: &Report,
) -> io::Result<()> {
    let source = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let time_label = if snapshot.stale {
        "Stale sample"
    } else {
        "Sampled"
    };
    let time = format_sample_time(snapshot.sampled_at().map_err(io::Error::other)?);
    writeln!(out, "\n## {label}\n")?;
    writeln!(out, "- **Snapshot** {}", literal(&source))?;
    writeln!(out, "- **{time_label}** {time}")?;
    writeln!(out, "- **Scope** {}", literal(&snapshot.scope.label()))?;
    if !snapshot.scope.filter.is_empty() {
        writeln!(
            out,
            "- **Capture filter** {}",
            literal(&snapshot.scope.filter)
        )?;
    }
    writeln!(
        out,
        "- **Usage reported** {} of {} containers",
        snapshot.reported_containers,
        snapshot.containers.len()
    )
}

fn write_change(mut out: impl Write, change: &Change<'_>) -> io::Result<()> {
    writeln!(out, "\n### {}\n", literal(&change.display_name()))?;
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
            Sort::Cpu | Sort::MemoryLimit => change.format_delta(metric, format_points),
            Sort::Memory => change.format_delta(metric, memory_bytes),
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
