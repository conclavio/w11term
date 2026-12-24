//! Align the fields on two actual source rows, independently of their
//! horizontal offsets or of the order chosen by the installed utility.
use super::{Comparison, probe_comparison_issue};

mod meaning;

pub struct ColumnComparison<'a> {
    probe: &'a str,
    readings: Option<[usize; 2]>,
    pub interval: Option<usize>,
    pub lines: [Option<usize>; 2],
    pub issue: Option<&'static str>,
    pub fields: Vec<ColumnChange<'a>>,
    pub journals: Option<super::JournalPair>,
}

pub struct ColumnChange<'a> {
    pub name: &'a str,
    pub meaning: Option<String>,
    pub values: [Option<&'a str>; 2],
    pub delta: Option<String>,
}

impl ColumnComparison<'_> {
    pub fn has_measurements(&self) -> bool {
        self.fields.iter().any(|f| f.delta.is_some())
    }

    /// Only known measurements with a pair of validated decimals receive a
    /// delta. Never include identity fields or arbitrary text in this scope.
    pub fn into_measurements(mut self) -> Option<Self> {
        self.fields.retain(|f| f.delta.is_some());
        (!self.fields.is_empty()).then_some(self)
    }

    pub fn labels(&self) -> [&'static str; 2] {
        if self.readings.is_some() {
            ["Pinned", "Current"]
        } else {
            super::SIDES
        }
    }

    pub fn caption(&self) -> String {
        let source = self
            .interval
            .map_or_else(|| "Summary rows".into(), |n| format!("Interval {n}"));
        let [a, b] = self
            .lines
            .map(|n| n.map_or_else(|| "missing".into(), |n| format!("line {n}")));
        if let Some([first, second]) = self.readings {
            return format!(
                "{} · Pinned interval {first} ({a}) · Current interval {second} ({b})",
                crate::diagnostic_text::approval_text(self.probe)
            );
        }
        format!(
            "{source} · {} · Before {a} · After {b}",
            crate::diagnostic_text::approval_text(self.probe)
        )
    }

    pub fn units(&self) -> Option<&'static str> {
        self.fields
            .iter()
            .any(|f| f.delta.as_deref().is_some_and(|s| s.ends_with(" pp")))
            .then_some("pp = percentage points")
    }

    /// Plain text for one displayed pair only. Keep every remote field
    /// inside a cell, including process names containing tabs or pipes.
    pub fn copy_text(&self) -> Option<String> {
        use std::fmt::Write;
        if self.fields.is_empty() {
            return None;
        }
        let mut text = self.caption();
        if let Some(issue) = self.issue {
            write!(text, "\r\n{issue} · Changes unavailable").ok()?;
        }
        let [left, right] = self.labels();
        write!(text, "\r\n\r\n| Field | {left} | {right} | Change | Meaning |\r\n| --- | --- | --- | --- | --- |").ok()?;
        use super::markdown_cell as cell;
        for field in &self.fields {
            let [before, after] = field.values.map(|value| cell(value.unwrap_or("—")));
            let delta = field.delta.as_deref().unwrap_or("—");
            write!(
                text,
                "\r\n| {} | {before} | {after} | {delta} | {} |",
                cell(field.name),
                field.meaning.as_deref().unwrap_or("—")
            )
            .ok()?;
        }
        if let Some(units) = self.units() {
            write!(text, "\r\n\r\n{units}").ok()?;
        }
        Some(text)
    }
}

impl Comparison {
    pub fn has_columns(&self, index: usize) -> bool {
        let Some(change) = self.changes.get(index) else {
            return false;
        };
        self.reports.iter().all(|report| {
            report.collection.samples[change.probe]
                .fallback_source()
                .is_none()
        }) && (0..2).any(|side| {
            self.observation_metric(change, side).is_some()
                && self.observation_line(change, side).is_some()
        })
    }

    /// When either interval has a gap, keep the opposite reading in place.
    /// A stale selection outside both charts follows the chart overview.
    pub fn compare_columns(
        &self,
        index: usize,
        selected: Option<usize>,
    ) -> Option<ColumnComparison<'_>> {
        if !self.has_columns(index) {
            return None;
        }
        let change = &self.changes[index];
        let probe = change.probe;
        let reports = self.reports.each_ref().map(|r| r.as_ref());

        let pair = selected.and_then(|n| {
            let pair = self.interval_pair(change)?;
            pair.sides
                .iter()
                .any(|s| (1..=s.reported()).contains(&n))
                .then_some((n, pair))
        });
        let lines = [0, 1].map(|side| match &pair {
            Some((n, pair)) => pair.sides[side].value_at(*n).map(|(_, line)| line),
            None => self.observation_line(change, side).map(|(line, _)| line),
        });
        ColumnComparison::align(
            reports,
            probe,
            lines,
            pair.map(|(n, _)| n),
            None,
            probe_comparison_issue(reports, probe, self.same_endpoint()),
        )
    }
}

impl<'a> ColumnComparison<'a> {
    /// Both (interval, line) positions come from a single observed series.
    /// Keep their selection order even when the pinned reading came later.
    pub fn within_report(
        report: &'a super::TriageReport,
        probe: usize,
        positions: [(usize, usize); 2],
    ) -> Option<Self> {
        if positions.iter().any(|&(n, line)| n == 0 || line == 0)
            || positions[0].0 == positions[1].0
            || positions[0].1 == positions[1].1
            || report
                .collection
                .samples
                .get(probe)?
                .fallback_source()
                .is_some()
        {
            return None;
        }
        let sources = [report; 2];
        Self::align(
            sources,
            probe,
            positions.map(|(_, line)| Some(line)),
            None,
            Some(positions.map(|(n, _)| n)),
            probe_comparison_issue(sources, probe, true),
        )
    }

    fn align(
        reports: [&'a super::TriageReport; 2],
        probe: usize,
        lines: [Option<usize>; 2],
        interval: Option<usize>,
        readings: Option<[usize; 2]>,
        issue: Option<&'static str>,
    ) -> Option<Self> {
        let id = reports[0].collection.samples[probe].id.as_str();
        let commands = reports.map(|r| r.target.probes[probe].command.as_str());
        let mut table = ColumnComparison {
            probe: id,
            interval,
            readings,
            lines,
            issue,
            fields: Vec::new(),
            journals: None,
        };
        let mut clocks = [None; 2];
        // Preserve Before order, then append names only present in After.
        for (side, line) in lines.into_iter().enumerate() {
            let Some(line) = line else {
                table.issue.get_or_insert("No paired reading");
                continue;
            };
            let Some(columns) = reports[side].collection.samples[probe].reading_columns(line)
            else {
                table.issue.get_or_insert("Unrecognized column layout");
                continue;
            };
            for (name, value) in columns {
                // Clocks are already displayed in the user's chosen zone above.
                if name == "Time" {
                    if id != "top" && clocks[side].replace(value).is_some() {
                        table.issue = Some("Duplicate clocks");
                    }
                    continue;
                }
                let name = match (id, name) {
                    ("iostat", "Device:") => "Device",
                    _ => name,
                };
                if let Some(field) = table.fields.iter_mut().find(|f| f.name == name) {
                    if field.values[side].replace(value).is_some() {
                        table.issue = Some("Duplicate column headings");
                        table.fields.clear();
                        return Some(table);
                    }
                } else {
                    let mut values = [None; 2];
                    values[side] = Some(value);
                    table.fields.push(ColumnChange {
                        name,
                        meaning: meaning::meaning(id, name, commands),
                        values,
                        delta: None,
                    });
                }
            }
        }
        if table.issue.is_none() {
            let identity: &[&str] = match id {
                "mpstat" => &["CPU"],
                "iostat" => &["Device"],
                "sar-dev" => &["IFACE"],
                "pidstat" if readings.is_some() => &["UID", "Command", "PID"],
                "pidstat" => &["UID", "Command"],
                _ => &[],
            };
            if !identity.iter().all(|&name| {
                table.fields.iter().any(|field| {
                    field.name == name
                        && field.values[0].is_some()
                        && field.values[0] == field.values[1]
                })
            }) {
                table.issue = Some("Different resources");
            } else {
                for field in &mut table.fields {
                    if let [Some(a), Some(b)] = field.values {
                        field.delta = difference(id, field.name, a, b);
                    }
                }
            }
        }
        if table.issue.is_none() && table.has_measurements() {
            table.journals =
                super::JournalPair::new(reports.map(|r| &r.collection.samples[probe]), clocks);
        }
        Some(table)
    }
}

// The input is already a printed decimal. Subtract in those exact units so
// that large counters do not lose low digits and unchanged fields stay zero.
fn decimal(text: &str) -> Option<(i128, usize)> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || whole.len() > 28
        || frac.len() > 9
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value = whole.parse::<i128>().ok()? * 10i128.pow(frac.len() as u32)
        + if frac.is_empty() {
            0
        } else {
            frac.parse::<i128>().ok()?
        };
    Some((value, frac.len()))
}

fn difference(id: &str, name: &str, a: &str, b: &str) -> Option<String> {
    let percent = match meaning::field(id, name)?.1 {
        meaning::Kind::Label => return None,
        meaning::Kind::Number => false,
        meaning::Kind::Percent => true,
    };
    let (a, left) = decimal(a)?;
    let (b, right) = decimal(b)?;
    let width = left.max(right);
    let scale = 10i128.pow(width as u32);
    let a = a * 10i128.pow((width - left) as u32);
    let b = b * 10i128.pow((width - right) as u32);
    if matches!(name, "r" | "b") && (a % scale != 0 || b % scale != 0) {
        return None;
    }
    let delta = b - a;
    let sign = if delta < 0 {
        "-"
    } else if delta > 0 {
        "+"
    } else {
        ""
    };
    let n = delta.abs();
    let mut value = format!("{sign}{}", n / scale);
    if n % scale != 0 {
        value.push('.');
        value.push_str(format!("{:0width$}", n % scale).trim_end_matches('0'));
    }
    if percent {
        value.push_str(" pp");
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_preserves_gaps_and_keeps_untrusted_fields_inside_one_cell() {
        let mut table = ColumnComparison {
            probe: "pidstat",
            readings: None,
            interval: Some(3),
            lines: [None, Some(9)],
            issue: Some("No paired reading"),
            fields: vec![],
            journals: None,
        };
        assert!(table.copy_text().is_none());
        table.fields.push(ColumnChange {
            name: "Command",
            meaning: meaning::meaning("pidstat", "Command", ["pidstat"; 2]),
            values: [None, Some("a\\b|c\tz\r\n=3\u{202e}")],
            delta: None,
        });
        let text = table.copy_text().unwrap();
        assert!(text.starts_with("Interval 3 · pidstat · Before missing · After line 9\r\nNo paired reading · Changes unavailable"));
        assert_eq!(text.lines().count(), 6);
        assert!(
            text.ends_with(r"| Command | — | a\\b\|c\tz\r\n=3\u{202e} | — | Process name |"),
            "{text}"
        );
    }

    #[test]
    fn field_meanings_respect_the_utility_recipe_and_header() {
        let label = |id, name| meaning::field(id, name).unwrap().0;
        assert_eq!(label("mpstat", "CPU"), "Logical CPU");
        assert_eq!(label("pidstat", "CPU"), "Assigned CPU");
        assert_eq!(label("pidstat", "%wait"), "Waiting to run (%)");
        assert_eq!(label("mpstat", "%iowait"), "CPU I/O wait (%)");
        assert_eq!(label("sar-dev", "rxkB/s"), "Receive rate (KiB/s)");
        assert_eq!(label("sar-tcp", "retrseg/s"), label("sar-tcp", "retrans/s"));
        assert_eq!(label("iostat", "avgrq-sz"), "Mean request size (sectors)");
        assert_eq!(label("iostat", "areq-sz"), "Mean request size (KiB)");
        assert_eq!(
            difference("iostat", "areq-sz", "12", "20").as_deref(),
            Some("+8")
        );
        assert!(difference("iostat", "future/s", "1", "2").is_none());
        assert!(difference("mpstat", "%unknown", "1", "2").is_none());
        assert!(meaning::field("pidstat", "wa").is_none());
        assert_eq!(
            meaning::meaning("vmstat", "free", ["vmstat 1 5"; 2]).as_deref(),
            Some("Unused RAM (KiB)")
        );
        assert_eq!(
            meaning::meaning("free", "free", ["free -m"; 2]).as_deref(),
            Some("Unused RAM (MiB)")
        );
        assert_eq!(
            meaning::meaning("free", "free", ["free -m", "free -g"]).as_deref(),
            Some("Unused RAM")
        );
    }

    #[test]
    fn subtracts_printed_decimals_without_converting_ids_or_rounding_counts() {
        let delta = |id, key, a, b| difference(id, key, a, b).unwrap();
        assert_eq!(delta("iostat", "await", "9.84", "9.99"), "+0.15");
        assert_eq!(delta("mpstat", "%idle", "99.9", "99.01"), "-0.89 pp");
        assert_eq!(delta("pidstat", "%CPU", "125.0", "125"), "0 pp");
        assert_eq!(
            delta("vmstat", "free", "9007199254740992", "9007199254740993"),
            "+1"
        );
        assert_eq!(delta("vmstat", "us", "38.7", "0.0"), "-38.7 pp");
        assert!(difference("vmstat", "b", "0", "0.5").is_none());
        assert!(difference("vmstat", "us", "1e20", "1.0").is_none());
        for field in ["CPU", "PID", "UID", "Command", "unrecognized"] {
            assert!(difference("pidstat", field, "1", "2").is_none());
        }
    }
}
