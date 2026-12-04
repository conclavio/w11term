use super::{Action, message, report};
use crate::app::{TerminalApp, host_groups::address::Endpoint};
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use std::collections::{BTreeMap, BTreeSet};
use w11term::diagnostic_text::{bytes, signed_delta};
use windows_reactor::*;

pub struct Comparison {
    baseline: String,
    current: String,
    rows: Vec<Row>,
}

struct Row {
    name: String,
    detail: String,
}

fn by_endpoint(report: &report::Report) -> Result<BTreeMap<Endpoint, Vec<&report::Host>>> {
    let mut hosts = BTreeMap::<_, Vec<_>>::new();
    for host in &report.hosts {
        hosts
            .entry(host.key().context("Invalid SSH endpoint in group report")?)
            .or_default()
            .push(host);
    }
    Ok(hosts)
}

impl Comparison {
    pub(super) fn new(baseline: report::Report, current: report::Report) -> Result<Self> {
        let before = by_endpoint(&baseline)?;
        let after = by_endpoint(&current)?;
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        for host in current.hosts.iter().chain(&baseline.hosts) {
            let key = host.key().context("Invalid SSH endpoint in group report")?;
            let old = before.get(&key).map_or(&[][..], Vec::as_slice);
            let new = after.get(&key).map_or(&[][..], Vec::as_slice);
            if !seen.insert(key) {
                continue;
            }
            let detail = match (old, new) {
                ([old], [new]) => compare_readings(old, new),
                ([], [new]) => unmatched("Only in current check", new),
                ([old], []) => unmatched("Only in baseline report", old),
                (old, new) => format!(
                    "Ambiguous endpoint · {} baseline entries · {} current entries",
                    old.len(),
                    new.len(),
                ),
            };
            rows.push(Row {
                name: format!("{} · {}", host.name, host.endpoint),
                detail,
            });
        }
        Ok(Self {
            baseline: completion("Baseline", &baseline)?,
            current: completion("Current", &current)?,
            rows,
        })
    }

    pub(super) fn view(
        &self,
        id: super::TabId,
        revision: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text("SSH group Health comparison")
                        .font_size(24.0),
                    caption(&self.baseline),
                    caption(&self.current),
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(
                            ctx.callback(move |_| message(id, Action::CloseComparison(revision))),
                        )
                        .content("Back to Health report"),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(12.0).keyed_children(
                        self.rows.iter().enumerate().map(|(i, row)| {
                            KeyedView::new(
                                i,
                                StackPanel::new()
                                    .spacing(4.0)
                                    .children((caption(&row.name), caption(&row.detail))),
                            )
                        }),
                    )),
            ))
    }
}

fn caption(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}

fn completion(label: &str, report: &report::Report) -> Result<String> {
    let completed = DateTime::parse_from_rfc3339(&report.completed_at)
        .context("Invalid SSH group Health completion time")?
        .with_timezone(&Local);
    Ok(format!(
        "{label} · {} · {}",
        report.group,
        completed.format("%Y-%m-%d %H:%M:%S %:z"),
    ))
}

fn unmatched(label: &str, host: &report::Host) -> String {
    match host.error.as_deref() {
        Some(error) => format!("{label}\n{error}"),
        None => label.into(),
    }
}

fn compare_readings(before: &report::Host, after: &report::Host) -> String {
    let (Some(before), Some(after)) = (&before.reading, &after.reading) else {
        let baseline = before.error.as_deref().unwrap_or("Reading available");
        let current = after.error.as_deref().unwrap_or("Reading available");
        return format!("Baseline · {baseline}\nCurrent · {current}");
    };
    let cpu = before.cpu_percent.zip(after.cpu_percent).map_or_else(
        || "unavailable".into(),
        |(old, new)| format!("{:+} pp", i16::from(new) - i16::from(old)),
    );
    let ram = signed_delta(before.memory_used_bytes, after.memory_used_bytes, bytes);
    format!(
        "CPU {cpu} · RAM {ram} used · 1 min load {:+.2}",
        after.load_one_minute - before.load_one_minute,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn host(name: &str, endpoint: &str) -> Value {
        json!({
            "name": name,
            "endpoint": endpoint,
            "pane_id": 1,
            "profile": null,
            "status": "sampled",
            "reading": {
                "sampled_at": "2026-01-01T00:00:01.000-08:00",
                "cpu_percent": 20,
                "memory_used_bytes": 2048,
                "memory_total_bytes": 4096,
                "load_one_minute": 0.5,
            },
            "error": null,
        })
    }

    fn document(hosts: Vec<Value>) -> Value {
        json!({
            "kind": "w11term-ssh-group-health",
            "schema_version": 1,
            "group": "Fixture",
            "started_at": "2026-01-01T00:00:00.000-08:00",
            "completed_at": "2026-01-01T00:00:02.000-08:00",
            "sort": "roster",
            "hosts": hosts,
        })
    }

    fn parse(document: &Value) -> Result<report::Report> {
        report::Report::parse(&serde_json::to_vec(document)?)
    }

    #[test]
    fn matches_normalized_ssh_endpoints_and_preserves_scope_differences() {
        let old = parse(&document(vec![
            host("Old title", "pilot@EXAMPLE.COM:22"),
            host("Old port", "pilot@host:2222"),
            host("Different account", "Pilot@case:22"),
            host("IPv6", "pilot@[2001:0db8::0001]:22"),
        ]))
        .unwrap();
        let mut renamed = host("New title", "pilot@example.com:22");
        renamed["pane_id"] = json!(42);
        renamed["reading"]["cpu_percent"] = Value::Null;
        renamed["reading"]["memory_used_bytes"] = json!(1024);
        renamed["reading"]["load_one_minute"] = json!(0.25);
        let new = parse(&document(vec![
            renamed,
            host("New port", "pilot@host:22"),
            host("New account", "pilot@case:22"),
            host("Same IPv6", "pilot@[2001:db8::1]:22"),
        ]))
        .unwrap();
        let comparison = Comparison::new(old, new).unwrap();
        let rows = comparison.rows;
        assert_eq!(rows.len(), 6);
        assert!(rows[0].name.starts_with("New title"));
        assert_eq!(
            rows[0].detail,
            "CPU unavailable · RAM −1.0 KiB used · 1 min load -0.25"
        );
        assert_eq!(rows[1].detail, "Only in current check");
        assert_eq!(rows[2].detail, "Only in current check");
        assert!(rows[3].detail.starts_with("CPU +0 pp"));
        assert_eq!(rows[4].detail, "Only in baseline report");
        assert_eq!(rows[5].detail, "Only in baseline report");
    }

    #[test]
    fn duplicate_endpoints_do_not_select_an_arbitrary_reading() {
        let old = parse(&document(vec![host("One", "pilot@host:22")])).unwrap();
        let new = parse(&document(vec![
            host("First", "pilot@host:22"),
            host("Other pane", "pilot@HOST:22"),
        ]))
        .unwrap();
        let comparison = Comparison::new(old, new).unwrap();
        assert_eq!(comparison.rows.len(), 1);
        assert_eq!(
            comparison.rows[0].detail,
            "Ambiguous endpoint · 1 baseline entries · 2 current entries"
        );
    }

    #[test]
    fn rejects_unsupported_reports_and_inconsistent_measurements() {
        let mut saved = document(vec![host("One", "pilot@host:22")]);
        saved["schema_version"] = json!(2);
        assert!(format!("{:#}", parse(&saved).err().unwrap()).contains("Expected a version 1"));
        saved["schema_version"] = json!(1);
        saved["hosts"][0]["reading"]["memory_used_bytes"] = json!(8192);
        assert!(
            format!("{:#}", parse(&saved).err().unwrap()).contains("Invalid CPU, memory, or load")
        );
    }
}
