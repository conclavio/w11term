use super::super::report::Report as MemoryReport;
use super::{Comparison, Row, Section};
use crate::diagnostic_text::{markdown_literal as literal, safe_text, ssh_endpoint};
use chrono::{Local, SecondsFormat};
use serde::Serialize;
use std::{
    io::{self, Write},
    num::NonZeroU32,
    path::Path,
};

#[derive(Serialize)]
pub(super) struct Sample<'a> {
    name: String,
    endpoint: Endpoint<'a>,
    process: Process,
    sampled_at: String,
    stale: bool,
}

impl<'a> Sample<'a> {
    pub(super) fn new(path: &Path, reading: &'a MemoryReport) -> Self {
        let (host, user, port) = reading.endpoint();
        let (pid, start_time_ticks) = reading.identity();
        Self {
            name: source_name(path),
            endpoint: Endpoint { host, user, port },
            process: Process {
                pid,
                start_time_ticks,
            },
            sampled_at: reading
                .sampled_at
                .to_rfc3339_opts(SecondsFormat::AutoSi, false),
            stale: reading.stale,
        }
    }
}

#[derive(Serialize)]
struct Endpoint<'a> {
    host: &'a str,
    user: &'a str,
    port: u16,
}

#[derive(Serialize)]
struct Process {
    pid: NonZeroU32,
    start_time_ticks: u64,
}

#[derive(Serialize)]
struct Report<'a> {
    kind: &'static str,
    schema_version: u32,
    before: Sample<'a>,
    after: Sample<'a>,
    different_process: bool,
    sections: Vec<OutputSection<'a>>,
}

#[derive(Serialize)]
struct OutputSection<'a> {
    id: &'static str,
    title: &'static str,
    rows: Vec<&'a Row>,
}

impl Comparison {
    pub fn write_json(
        &self,
        paths: [&Path; 2],
        mut output: impl Write,
        changes_only: bool,
    ) -> io::Result<()> {
        let [before, after] = [0, 1].map(|index| Sample::new(paths[index], &self.sides[index]));
        let report = Report {
            kind: "w11term-ssh-process-memory-comparison",
            schema_version: 1,
            before,
            after,
            different_process: self.different_process(),
            sections: self.output_sections(changes_only).collect(),
        };
        serde_json::to_writer_pretty(&mut output, &report)?;
        writeln!(output)?;
        output.flush()
    }

    pub fn write_markdown(
        &self,
        paths: [&Path; 2],
        mut output: impl Write,
        changes_only: bool,
    ) -> io::Result<()> {
        writeln!(output, "# SSH process memory comparison\n")?;
        if self.different_process() {
            writeln!(
                output,
                "Different recorded SSH endpoints or process identities.\n"
            )?;
        }
        for ((side, path), report) in ["Before", "After"].into_iter().zip(paths).zip(&self.sides) {
            let (host, user, port) = report.endpoint();
            let endpoint = safe_text(&ssh_endpoint(user, host, port));
            let (pid, start) = report.identity();
            let sampled = report
                .sampled_at
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z");
            let stale = if report.stale { " (stale)" } else { "" };
            writeln!(output, "## {side}\n")?;
            writeln!(
                output,
                "- Report {}",
                literal(&safe_text(&source_name(path)))
            )?;
            writeln!(output, "- SSH endpoint {}", literal(&endpoint))?;
            writeln!(output, "- PID {pid} · Start tick {start}")?;
            writeln!(output, "- Sampled {sampled}{stale}\n")?;
        }
        let mut sections = self.output_sections(changes_only).peekable();
        if sections.peek().is_none() {
            if self.sections.is_empty() {
                writeln!(output, "No process memory counters available.")?;
            } else {
                writeln!(output, "No differences in the readings.")?;
            }
        }
        for section in sections {
            writeln!(output, "## {}\n", section.title)?;
            for row in section.rows {
                let [before, after] = row.display_values();
                write!(
                    output,
                    "- {} · Before {} · After {}",
                    literal(&row.label),
                    literal(&before),
                    literal(&after),
                )?;
                if let Some(delta) = row.display_delta() {
                    write!(output, " · Change {}", literal(&delta))?;
                }
                writeln!(output)?;
            }
            writeln!(output)?;
        }
        output.flush()
    }

    fn output_sections(&self, changes_only: bool) -> impl Iterator<Item = OutputSection<'_>> {
        self.sections
            .iter()
            .filter_map(move |Section { id, title, rows }| {
                let rows: Vec<_> = rows
                    .iter()
                    .filter(|row| !changes_only || row.changed)
                    .collect();
                (!rows.is_empty()).then_some(OutputSection { id, title, rows })
            })
    }
}

fn source_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
