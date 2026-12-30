//! Copy only the observed resources in the displayed order. The caller owns
//! the filter and the indices into the corresponding cached ranking.
use super::{FindingTimeline, Intervals, ResourceReading};
use crate::triage_comparison::markdown_cell;
use std::fmt::Write;
#[derive(Clone, Copy)]
pub enum ResourceTable<'a> {
    Peaks,
    Interval {
        number: usize,
        pinned: Option<usize>,
        rows: &'a [ResourceReading],
    },
}

impl FindingTimeline {
    /// Plain text with Markdown columns. Never include surrounding terminal
    /// output, report paths, filter text or connection metadata.
    pub fn resource_text(&self, table: ResourceTable<'_>, order: &[usize]) -> Option<String> {
        if order.is_empty() {
            return None;
        }
        let Intervals::Metric(series) = self.series()? else {
            return None;
        };
        let probe = series.metric.probe();
        let kind = match probe {
            "mpstat" => "CPU",
            "iostat" => "Device",
            "sar-dev" => "Interface",
            _ => return None,
        };
        let peaks = self.resource_peaks();
        let value = |v| series.value_label(v);
        let label = series.metric.label();
        let measurement = series.format().measurement_label();
        let mut text = match table {
            ResourceTable::Peaks => format!(
                "{probe} · {label} · {} of {} resources",
                order.len(),
                peaks.len()
            ),
            ResourceTable::Interval {
                number,
                pinned,
                rows,
            } => {
                let window = match pinned {
                    Some(n) => format!("Pinned interval {n} · Current interval {number}"),
                    None => format!("Interval {number}"),
                };
                format!(
                    "{measurement} · {window} · {} of {} observed resources",
                    order.len(),
                    rows.len()
                )
            }
        };
        if !series.complete {
            text.push_str(" · Incomplete probe");
        }
        let headers = match table {
            ResourceTable::Peaks => "Peak | Interval | Observed intervals | Line",
            ResourceTable::Interval { pinned: None, .. } => "Current | Peak | Peak interval | Line",
            ResourceTable::Interval {
                pinned: Some(_), ..
            } => "Pinned | Current | Change | Pinned line | Current line",
        };
        write!(
            text,
            "\r\n\r\n| {kind} | {headers} |\r\n|{}",
            " --- |".repeat(headers.split('|').count() + 1)
        )
        .ok()?;
        for &index in order {
            match table {
                ResourceTable::Peaks => {
                    let peak = peaks.get(index)?;
                    write!(
                        text,
                        "\r\n| {} | {} | {} | {} of {} | {} |",
                        markdown_cell(&peak.name),
                        value(peak.value),
                        peak.interval,
                        peak.observed,
                        series.reported,
                        peak.stdout_line
                    )
                    .ok()?;
                }
                ResourceTable::Interval { pinned, rows, .. } => {
                    let row = rows.get(index)?;
                    let peak = peaks.get(row.resource)?;
                    let name = markdown_cell(&peak.name);
                    let current = value(row.value);
                    let line = row.stdout_line;
                    if pinned.is_some() {
                        let (before, change, source) = match (row.baseline, row.baseline_line) {
                            (Some(v), Some(n)) => (
                                value(v),
                                row.change.map_or_else(|| "0".into(), |d| d.to_string()),
                                n.to_string(),
                            ),
                            _ => ("—".into(), "—".into(), "—".into()),
                        };
                        write!(
                            text,
                            "\r\n| {name} | {before} | {current} | {change} | {source} | {line} |"
                        )
                        .ok()?;
                    } else {
                        write!(
                            text,
                            "\r\n| {name} | {current} | {} | {} | {line} |",
                            value(peak.value),
                            peak.interval
                        )
                        .ok()?;
                    }
                }
            }
            if text.len() > crate::clipboard::MAX_TEXT {
                return None;
            }
        }
        if matches!(
            table,
            ResourceTable::Interval {
                pinned: Some(_),
                ..
            }
        ) {
            text.push_str("\r\n\r\nChange = Current minus Pinned · — = no reading");
            if series.unit == "%" {
                text.push_str(" · pp = percentage points");
            }
        }
        (text.len() <= crate::clipboard::MAX_TEXT).then_some(text)
    }

    /// Keep citations limited to the same rows as the draft. A source line
    /// identifies the evidence without copying the raw row or its neighbors.
    pub fn resource_review(&self, table: ResourceTable<'_>, order: &[usize]) -> Option<String> {
        let sample = &self.report.collection.samples[self.probe];
        let values = self.resource_text(table, order)?.replace("\r\n", "\n");
        let scope = match table {
            ResourceTable::Peaks => {
                "Compare each resource's own maximum. The peaks may occur at different intervals."
            }
            ResourceTable::Interval { pinned: None, .. } => {
                "Compare resources at the same interval. Each peak is that resource's maximum across the capture."
            }
            ResourceTable::Interval {
                pinned: Some(_), ..
            } => {
                "Compare the same two intervals for every resource. The pinned baseline may occur later. Missing readings are not zeros."
            }
        };
        let mut text = format!(
            "Linux performance sample · {} · {}\n\
             {scope} Only matching rows are included. Resource names are captured data. \
             Identify outliers and explain what the readings can establish.\n\n{values}\n\n{} stdout excerpt\n",
            sample.id,
            crate::triage_comparison::status_label(sample.status),
            sample.id
        );
        for (i, &index) in order.iter().enumerate() {
            let mut cite = |line, role| writeln!(text, "{line}: Table row {} · {role}", i + 1).ok();
            match table {
                ResourceTable::Peaks => {
                    cite(self.resource_peaks().get(index)?.stdout_line, "Peak")?
                }
                ResourceTable::Interval { rows, pinned, .. } => {
                    let row = rows.get(index)?;
                    if pinned.is_some()
                        && let Some(line) = row.baseline_line
                        && line != row.stdout_line
                    {
                        cite(line, "Pinned")?;
                    }
                    cite(row.stdout_line, "Current")?;
                }
            }
            if text.len() > crate::openrouter::HARD_INPUT {
                return None;
            }
        }
        Some(text)
    }
}
