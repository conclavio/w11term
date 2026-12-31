//! Share the same six readings as the local batch grid, without including
//! endpoint names, timestamps, error text, source lines or device names.
use super::{TriageFinding, TriageReport, check_complete, coverage_summary};
use crate::ssh::{TriageBatch, TriageBatchStatus, TriageMetric, triage::Unit};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::PathBuf,
    sync::Arc,
};

/// Keep validated reports and local errors separate from exportable values.
pub enum Host {
    Collected(Arc<TriageReport>, PathBuf),
    Unavailable(String),
    Failed,
}

impl Host {
    pub fn load(batch: &TriageBatch, index: usize) -> Self {
        if batch
            .targets()
            .get(index)
            .is_some_and(|target| matches!(target.status, TriageBatchStatus::Failed { .. }))
        {
            return Self::Failed;
        }
        match batch.load_report(index) {
            Ok((report, path)) => Self::Collected(Arc::new(report), path),
            Err(error) => Self::Unavailable(crate::diagnostic_text::approval_text_preview(
                &error.to_string(),
                200,
            )),
        }
    }

    pub fn column(&self) -> Column<'_> {
        match self {
            Self::Collected(report, _) => Column::Report(report),
            Self::Unavailable(_) => Column::Unavailable,
            Self::Failed => Column::Failed,
        }
    }
}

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
    let (measured, text) = render(columns);
    measured.then_some(text)
}

fn render(columns: &[Column<'_>]) -> (bool, String) {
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
    (
        measured,
        format!(
            "Linux performance across hosts\r\n\r\n{}\r\n\r\nPeaks may come from different intervals. A dash means no reading. Partial readings come from incomplete checks.",
            lines.join("\r\n")
        ),
    )
}

fn json_reading(report: &TriageReport, metric: TriageMetric) -> Option<Value> {
    let value = reading(report, metric)?;
    let amount = value.finding.measurement(metric)?.amount;
    // The shared Unit serializer describes changes between two runs.
    // A single run reports absolute percentages.
    let unit = match metric.unit() {
        Unit::Percent => json!("percent"),
        other => json!(other),
    };
    Some(json!({
        "amount": amount,
        "unit": unit,
        "partial": value.partial,
        "check": metric.probe(),
        "line": value.finding.evidence_anchor(),
    }))
}

fn json_host(index: usize, column: &Column<'_>) -> Value {
    let (status, report) = match column {
        Column::Report(report) => ("collected", Some(*report)),
        Column::Failed => ("failed", None),
        Column::Unavailable => ("unavailable", None),
    };
    let readings: BTreeMap<_, _> = metrics()
        .into_iter()
        .map(|(metric, _)| (metric, report.and_then(|r| json_reading(r, metric))))
        .collect();
    json!({
        "host": index + 1,
        "status": status,
        "checks_complete": report.map(super::complete_checks),
        "checks_total": report.map(|r| r.collection.samples.len()),
        "readings": readings,
    })
}

/// Offline exports preserve even a wholly failed collection as coverage data.
/// As in the grid, a missing or mismatched report never moves a later column.
pub fn write_summary(
    batch: &TriageBatch,
    output: &mut dyn Write,
    markdown: bool,
) -> io::Result<()> {
    let inputs: Vec<_> = (0..batch.targets().len())
        .map(|index| Host::load(batch, index))
        .collect();
    let columns: Vec<_> = inputs.iter().map(Host::column).collect();
    if markdown {
        return output.write_all(render(&columns).1.as_bytes());
    }
    let hosts: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| json_host(index, column))
        .collect();
    serde_json::to_writer(
        &mut *output,
        &json!({
            "kind": "w11term-linux-triage-host-metrics",
            "schema_version": 1,
            "hosts": hosts,
        }),
    )?;
    writeln!(output)
}
