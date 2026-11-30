use super::*;
use chrono::{Local, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};
use w11term::ssh::health::log_snapshot::Clock;

impl Report {
    pub(super) fn write_json(&self, mut output: impl Write) -> io::Result<()> {
        let [before, after] = self.sides;
        let [new, missing, frequency] = self.counts();
        let metadata = json!({
            "view": view_metadata(&self.rows),
            "grouping_regex": self.model.grouping.as_deref(),
            "before": capture_metadata(&self.model.captures[before]),
            "after": capture_metadata(&self.model.captures[after]),
            "counts": {
                "new": new,
                "missing": missing,
                "frequency": frequency,
                "unchanged": self.model.unchanged,
            },
        });
        output
            .write_all(b"{\"kind\":\"w11term-ssh-log-comparison\",\"version\":1,\"metadata\":")?;
        serde_json::to_writer(&mut output, &metadata)?;
        output.write_all(b",\"rows\":[")?;
        let cancel = TransferCancel::default();
        let mut first = true;
        self.sections(|_, table| {
            table
                .visit(&cancel, |row| {
                    let category = row
                        .category(before == 1)
                        .context("A comparison row has no change category")?;
                    let [before_count, after_count] =
                        self.sides.map(|side| row.occurrences.count[side]);
                    let [before_line, after_line] = self.sides.map(|side| {
                        let line = row.occurrences.first[side];
                        (line != 0).then_some(line)
                    });
                    if !first {
                        output.write_all(b",")?;
                    }
                    first = false;
                    output.write_all(b"\n")?;
                    serde_json::to_writer(
                        &mut output,
                        &ExportRow {
                            category: category_code(category),
                            message: &row.message,
                            before_count,
                            after_count,
                            delta: after_count as i128 - before_count as i128,
                            before_line,
                            after_line,
                        },
                    )?;
                    Ok(())
                })
                .map_err(io::Error::other)
        })?;
        output.write_all(b"\n]}\n")?;
        output.flush()
    }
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
}

fn category_code(category: Category) -> &'static str {
    match category {
        Category::New => "new",
        Category::Missing => "missing",
        Category::Frequency => "frequency",
    }
}

fn view_metadata(rows: &ReportRows) -> Value {
    match rows {
        ReportRows::All => json!({
            "scope": "all",
            "category": null,
            "order": "category_then_message",
            "filter": null,
        }),
        ReportRows::Current {
            group,
            filter,
            sort,
            ..
        } => {
            let category = match group {
                Group::All => "all_changes",
                Group::Category(category) => category_code(*category),
            };
            let order = match sort {
                Sort::Message => "message",
                Sort::Largest => "largest_change",
            };
            let filter = (!filter.text.is_empty()).then(|| {
                json!({
                    "text": filter.text,
                    "regex": filter.regex,
                    "match_case": filter.match_case,
                })
            });
            json!({"scope": "current", "category": category, "order": order, "filter": filter})
        }
    }
}

fn capture_metadata(capture: &Capture) -> Value {
    let header = &capture.header;
    let scope = match header.scope {
        Scope::Recent => json!({"kind": "recent"}),
        Scope::Retained => json!({"kind": "retained"}),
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
    json!({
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
    })
}
