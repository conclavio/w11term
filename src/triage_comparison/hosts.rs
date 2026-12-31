//! Share the same six readings as the local batch grid, without including
//! endpoint names, timestamps, error text, source lines or device names.
use super::{TriageFinding, TriageReport, check_complete, coverage_summary};
use crate::ssh::TriageMetric;

pub fn metrics() -> [(TriageMetric, &'static str); 6] {
    [
        TriageMetric::CpuBusy,
        TriageMetric::SystemIoWait,
        TriageMetric::AvailableMemory,
        TriageMetric::IoLatency,
        TriageMetric::InterfaceTraffic,
        TriageMetric::TcpRetransmits,
    ]
    .map(|metric| (metric, metric.label()))
}

pub enum Column<'a> {
    Report(&'a TriageReport),
    Unavailable,
    Failed,
}

pub struct Reading<'a> {
    pub index: usize,
    pub finding: &'a TriageFinding,
    pub partial: bool,
}

pub fn reading(report: &TriageReport, metric: TriageMetric) -> Option<Reading<'_>> {
    let (index, finding) = report
        .findings
        .iter()
        .enumerate()
        .find(|(_, finding)| finding.metric() == Some(metric))?;
    let sample = report
        .collection
        .samples
        .iter()
        .position(|sample| sample.id == finding.sample_id)?;
    Some(Reading {
        index,
        finding,
        partial: !check_complete(report, sample),
    })
}

/// A single format for the clipboard and editable analysis preview. Only
/// typed summary values are eligible, never unmeasured findings or raw rows.
pub fn markdown(columns: &[Column<'_>]) -> Option<String> {
    let mut lines = Vec::new();
    let mut row = |name: &str, values: Vec<String>| {
        lines.push(format!("| {name} | {} |", values.join(" | ")));
    };
    row(
        "Metric",
        (1..=columns.len()).map(|i| format!("Host {i}")).collect(),
    );
    row("---", vec!["---".into(); columns.len()]);
    row(
        "Coverage",
        columns
            .iter()
            .map(|column| match column {
                Column::Report(report) => coverage_summary(report),
                Column::Unavailable => "Report unavailable".into(),
                Column::Failed => "Collection failed".into(),
            })
            .collect(),
    );
    let mut measured = false;
    for (metric, label) in metrics() {
        row(
            label,
            columns
                .iter()
                .map(|column| {
                    if let Column::Report(report) = column
                        && let Some(value) = reading(report, metric)
                    {
                        measured = true;
                        let mut text = value.finding.anonymous_value();
                        if value.partial {
                            text.push_str(" · Partial");
                        }
                        text
                    } else {
                        "—".into()
                    }
                })
                .collect(),
        );
    }
    measured.then(|| format!(
        "Linux performance across hosts\r\n\r\n{}\r\n\r\nPeaks may come from different intervals. A dash means no reading. Partial readings come from incomplete checks.",
        lines.join("\r\n")
    ))
}
