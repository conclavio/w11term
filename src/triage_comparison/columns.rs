//! Align the fields on two actual source rows, independently of their
//! horizontal offsets or of the order chosen by the installed utility.
use super::{Comparison, probe_comparison_issue};

pub struct ColumnComparison<'a> {
    probe: &'a str,
    pub interval: Option<usize>,
    pub lines: [Option<usize>; 2],
    pub issue: Option<&'static str>,
    pub fields: Vec<ColumnChange<'a>>,
}

pub struct ColumnChange<'a> {
    pub name: &'a str,
    pub values: [Option<&'a str>; 2],
    pub delta: Option<String>,
}

impl ColumnComparison<'_> {
    pub fn caption(&self) -> String {
        let source = self
            .interval
            .map_or_else(|| "Summary rows".into(), |n| format!("Interval {n}"));
        let [a, b] = self
            .lines
            .map(|n| n.map_or_else(|| "missing".into(), |n| format!("line {n}")));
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
        text.push_str("\r\n\r\n| Field | Before | After | Change |\r\n| --- | --- | --- | --- |");
        let cell = |s: &str| {
            crate::diagnostic_text::approval_text(&s.replace('\\', "\\\\")).replace('|', "\\|")
        };
        for field in &self.fields {
            let [before, after] = field.values.map(|value| cell(value.unwrap_or("—")));
            let delta = field.delta.as_deref().unwrap_or("—");
            write!(
                text,
                "\r\n| {} | {before} | {after} | {delta} |",
                cell(field.name)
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
        let id = reports[0].collection.samples[probe].id.as_str();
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
        let mut table = ColumnComparison {
            probe: id,
            interval: pair.map(|(n, _)| n),
            lines,
            issue: probe_comparison_issue(reports, probe, self.same_endpoint()),
            fields: Vec::new(),
        };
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
    let percent = match (id, name) {
        ("vmstat", "us" | "sy" | "id" | "wa" | "st" | "gu") => true,
        (
            "vmstat",
            "r" | "b" | "swpd" | "free" | "buff" | "cache" | "si" | "so" | "bi" | "bo" | "in"
            | "cs",
        ) => false,
        ("uptime", "1m" | "5m" | "15m") => false,
        (
            "free",
            "total" | "used" | "free" | "shared" | "buff/cache" | "available" | "buffers" | "cache",
        ) => false,
        ("mpstat" | "pidstat" | "iostat" | "sar-dev", _) if name.starts_with('%') => true,
        ("sar-dev" | "sar-tcp" | "iostat", _) if name.ends_with("/s") => false,
        (
            "iostat",
            "await" | "r_await" | "w_await" | "d_await" | "f_await" | "aqu-sz" | "avgqu-sz"
            | "avgrq-sz" | "rareq-sz" | "wareq-sz" | "dareq-sz" | "svctm",
        ) => false,
        // Identity fields, timestamps and unknown measurements are display only.
        _ => return None,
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
            interval: Some(3),
            lines: [None, Some(9)],
            issue: Some("No paired reading"),
            fields: vec![],
        };
        assert!(table.copy_text().is_none());
        table.fields.push(ColumnChange {
            name: "Command",
            values: [None, Some("a\\b|c\tz\r\n=3\u{202e}")],
            delta: None,
        });
        let text = table.copy_text().unwrap();
        assert!(text.starts_with("Interval 3 · pidstat · Before missing · After line 9\r\nNo paired reading · Changes unavailable"));
        assert_eq!(text.lines().count(), 6);
        assert!(
            text.ends_with(r"| Command | — | a\\b\|c\tz\r\n=3\u{202e} | — |"),
            "{text}"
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
