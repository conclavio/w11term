use super::super::{Clock, Scope};
use super::*;
use crate::ssh::health::JournalSeverity;
use chrono::{Local, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};
use std::io;

pub enum JsonRows<'a> {
    All,
    Current {
        group: Group,
        filter: &'a Query,
        sort: Sort,
        table: &'a Table,
    },
}

impl Comparison {
    pub fn write_json(
        &self,
        mut output: impl Write,
        swapped: bool,
        rows: JsonRows<'_>,
    ) -> io::Result<()> {
        let sides = if swapped { [1, 0] } else { [0, 1] };
        let [before, after] = sides;
        let ordered = Category::ALL.map(|category| {
            let category = if swapped {
                category.swapped()
            } else {
                category
            };
            self.table(category).as_ref()
        });
        let [new, missing, frequency] = ordered.map(|table| table.len);
        let mut metadata = json!({
            "view": view_metadata(&rows),
            "grouping_regex": self.grouping.as_deref(),
            "before": capture_metadata(&self.captures[before]),
            "after": capture_metadata(&self.captures[after]),
            "first_entry_timing_changes": self.timing_table().map(|table| table.len),
            "counts": {
                "new": new,
                "missing": missing,
                "frequency": frequency,
                "unchanged": self.unchanged,
            },
        });
        if let Some(recorded) = self.docker_peak_verdict() {
            metadata["docker_peak_verdict"] = json!({
                "metric": recorded.metric,
                "verdict": recorded.verdict,
                "original_before": if before == recorded.original_before { "before" } else { "after" },
            });
        }
        output
            .write_all(b"{\"kind\":\"w11term-ssh-log-comparison\",\"version\":1,\"metadata\":")?;
        serde_json::to_writer(&mut output, &metadata)?;
        output.write_all(b",\"rows\":")?;
        match rows {
            JsonRows::All => {
                write_rows(&mut output, &ordered, sides, false)?;
                if let Some(table) = self.timing_table() {
                    output.write_all(b",\"timing_rows\":")?;
                    write_rows(&mut output, &[table], sides, true)?;
                }
            }
            JsonRows::Current { table, group, .. } => {
                write_rows(&mut output, &[table], sides, group == Group::Timing)?;
            }
        }
        output.write_all(b"}\n")?;
        output.flush()
    }
}

fn write_rows(
    output: &mut impl Write,
    tables: &[&Table],
    sides: [usize; 2],
    timing: bool,
) -> io::Result<()> {
    output.write_all(b"[")?;
    let cancel = TransferCancel::default();
    let mut first = true;
    for table in tables {
        table
            .visit(&cancel, |row| {
                let category = if timing {
                    "timing"
                } else {
                    category_code(
                        row.category(sides[0] == 1)
                            .context("A comparison row has no change category")?,
                    )
                };
                let [before_count, after_count] = sides.map(|side| row.occurrences.count[side]);
                let [before_line, after_line] = sides.map(|side| {
                    let line = row.occurrences.first[side];
                    (line != 0).then_some(line)
                });
                if !first {
                    output.write_all(b",")?;
                }
                first = false;
                output.write_all(b"\n")?;
                serde_json::to_writer(
                    &mut *output,
                    &ExportRow {
                        category,
                        message: &row.message,
                        before_count,
                        after_count,
                        delta: after_count as i128 - before_count as i128,
                        before_line,
                        after_line,
                        first_entry_timing: row.occurrences.first_timing(sides).map(|timing| {
                            ExportTiming {
                                before_ms: timing.before_ms,
                                after_ms: timing.after_ms,
                                delta_ms: timing.delta_ms(),
                            }
                        }),
                    },
                )?;
                Ok(())
            })
            .map_err(io::Error::other)?;
    }
    output.write_all(b"\n]")
}

#[derive(Serialize)]
struct ExportRow<'a> {
    category: &'static str,
    message: &'a str,
    before_count: usize,
    after_count: usize,
    delta: i128,
    before_line: Option<usize>,
    after_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_entry_timing: Option<ExportTiming>,
}

#[derive(Serialize)]
struct ExportTiming {
    before_ms: i64,
    after_ms: i64,
    delta_ms: i64,
}

fn category_code(category: Category) -> &'static str {
    match category {
        Category::New => "new",
        Category::Missing => "missing",
        Category::Frequency => "frequency",
    }
}

fn view_metadata(rows: &JsonRows<'_>) -> Value {
    match rows {
        JsonRows::All => json!({
            "scope": "all",
            "category": null,
            "order": "category_then_message",
            "filter": null,
        }),
        JsonRows::Current {
            group,
            filter,
            sort,
            ..
        } => {
            let category = match group {
                Group::All => "all_changes",
                Group::Category(category) => category_code(*category),
                Group::Timing => "timing",
            };
            let order = match sort {
                Sort::Message => "message",
                Sort::Largest if *group == Group::Timing => "largest_timing_shift",
                Sort::Largest => "largest_change",
                Sort::Timing => "largest_timing_shift",
            };
            let filter = filter_metadata(filter);
            json!({"scope": "current", "category": category, "order": order, "filter": filter})
        }
    }
}

pub(super) fn filter_metadata(filter: &Query) -> Option<Value> {
    (!filter.text.is_empty()).then(|| {
        json!({
            "text": filter.text,
            "regex": filter.regex,
            "match_case": filter.match_case,
        })
    })
}

pub(super) fn capture_metadata(capture: &Capture) -> Value {
    let header = &capture.header;
    let scope = match header.scope {
        Scope::Recent => json!({"kind": "recent"}),
        Scope::Retained => json!({"kind": "retained"}),
        Scope::SftpFile => json!({"kind": "sftp-file"}),
        Scope::Range(range) => {
            let (from, before) = range.bounds();
            let format = |instant: chrono::DateTime<chrono::Utc>| {
                instant
                    .with_timezone(&Local)
                    .to_rfc3339_opts(SecondsFormat::Secs, false)
            };
            json!({"kind": "time_range", "from": format(from), "before": format(before)})
        }
    };
    let timestamp_format = match header.clock {
        Clock::Windows => "windows_local",
        Clock::Original => "original",
    };
    let journal_minimum_severity = match header.severity {
        JournalSeverity::All => None,
        JournalSeverity::Notice => Some("notice"),
        JournalSeverity::Warning => Some("warning"),
        JournalSeverity::Error => Some("error"),
        JournalSeverity::Critical => Some("critical"),
    };
    let mut metadata = json!({
        "file_name": capture.name(),
        "ssh_endpoint": header.endpoint,
        "source": header.source,
        "scope": scope,
        "snapshot_timestamp_format": timestamp_format,
        "container_id": header.container_id,
        "journal_boot": header.boot.as_ref().map(|boot| boot.as_str()),
        "journal_minimum_severity": journal_minimum_severity,
        "lines_compared": capture.compared,
        "dropped_lines": header.dropped,
        "oversized_lines_skipped": capture.skipped,
        "some_lines_shortened": header.shortened,
    });
    if let Some(round) = &header.watch_round {
        metadata["watch_round"] = json!({
            "watch_name": round.watch_name,
            "watch_sha256": round.watch_sha256,
            "round": round.round,
            "completed_at": round.local_completion(),
        });
    }
    if let Some(sample) = &header.docker_sample {
        metadata["docker_sample"] = json!(sample);
    }
    metadata
}
