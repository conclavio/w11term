use super::{TriageBatch, TriageBatchComparison, TriageBatchStatus, TriageBatchTarget};
use crate::{diagnostic_text::safe_text, ssh::TriageBatchOutcome};
use serde::Serialize;
use std::{
    io::{self, Write},
    num::NonZeroU64,
    path::Path,
};

#[derive(Serialize)]
struct Matrix<'a> {
    kind: &'static str,
    schema_version: u8,
    before: Batch<'a>,
    after: Batch<'a>,
    rows: Vec<Row<'a>>,
}

#[derive(Serialize)]
pub(super) struct Batch<'a> {
    path: &'a Path,
    outcome: TriageBatchOutcome,
}

impl<'a> From<&'a TriageBatch> for Batch<'a> {
    fn from(batch: &'a TriageBatch) -> Self {
        Self {
            path: batch.path(),
            outcome: batch.outcome(),
        }
    }
}

#[derive(Serialize)]
struct Row<'a> {
    endpoint: &'a str,
    before: Side<'a>,
    after: Side<'a>,
    has_report_pair: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Side<'a> {
    Present {
        pane: NonZeroU64,
        connection_generation: NonZeroU64,
        #[serde(flatten)]
        status: &'a TriageBatchStatus,
    },
    Absent {
        status: &'static str,
    },
}

impl<'a> From<Option<&'a TriageBatchTarget>> for Side<'a> {
    fn from(target: Option<&'a TriageBatchTarget>) -> Self {
        match target {
            Some(target) => Self::Present {
                pane: target.pane,
                connection_generation: target.connection_generation,
                status: &target.status,
            },
            None => Self::Absent { status: "absent" },
        }
    }
}

impl TriageBatchComparison {
    /// Export the saved target matrix without opening per-target reports.
    pub fn write_json(&self, mut output: &mut dyn Write) -> io::Result<()> {
        let [before, after] = self
            .batches
            .each_ref()
            .map(|batch| Batch::from(batch.as_ref()));
        let matrix = Matrix {
            kind: "w11term-linux-triage-batch-comparison",
            schema_version: 1,
            before,
            after,
            rows: self
                .rows()
                .iter()
                .enumerate()
                .map(|(index, row)| Row {
                    endpoint: row.endpoint(),
                    before: self.side(index, 0).into(),
                    after: self.side(index, 1).into(),
                    has_report_pair: self.has_report_pair(index),
                })
                .collect(),
        };
        serde_json::to_writer_pretty(&mut output, &matrix).map_err(io::Error::other)?;
        writeln!(output)
    }

    /// Export a readable summary of the saved target matrix.
    pub fn write_text(&self, output: &mut dyn Write) -> io::Result<()> {
        writeln!(output, "Linux triage batch comparison")?;
        for (label, batch) in ["Before", "After"].into_iter().zip(&self.batches) {
            let outcome = match batch.outcome() {
                TriageBatchOutcome::Complete => "complete",
                TriageBatchOutcome::Partial => "partial",
                TriageBatchOutcome::Failed => "failed",
            };
            writeln!(
                output,
                "{label} {} ({outcome})",
                display(&batch.path().to_string_lossy())
            )?;
        }
        for (index, row) in self.rows().iter().enumerate() {
            writeln!(output, "\n{}", display(row.endpoint()))?;
            for (side, label) in ["Before", "After"].into_iter().enumerate() {
                write_side(output, label, self.side(index, side))?;
            }
        }
        Ok(())
    }
}

fn write_side(
    output: &mut dyn Write,
    label: &str,
    target: Option<&TriageBatchTarget>,
) -> io::Result<()> {
    let Some(target) = target else {
        return writeln!(output, "  {label} absent");
    };
    let (status, details) = match &target.status {
        TriageBatchStatus::Collected { report } => ("collected", report),
        TriageBatchStatus::Failed { error } => ("failed", error),
    };
    writeln!(
        output,
        "  {label} {status} (pane {}, generation {}) · {}",
        target.pane,
        target.connection_generation,
        display(details),
    )
}

fn display(text: &str) -> String {
    safe_text(text).replace('\t', "\\t")
}
