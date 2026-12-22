use super::{Sample, Table, clock_prefix, lines, numeric};

mod kernel;
mod top;

const MAX_FIELDS: usize = 64;

// Read the layout in force at the selected physical line. Different versions
// of the same utility can add, remove or reorder columns even within a report.
impl Sample {
    pub fn reading_columns(&self, line: usize) -> Option<Vec<(&str, &str)>> {
        if let Some(source) = self.fallback_source() {
            return kernel::reading(source, self.complete_fallback()?, line);
        }
        let id = self.id.as_str();
        if id == "top" {
            return self
                .top_rows()
                .find(|row| row.line == line)
                .map(|row| row.columns);
        }
        if id == "uptime" {
            let reading = super::uptime_reading(self)?;
            return (line == reading.line).then(|| {
                vec![
                    ("Time", reading.clock),
                    ("Up", reading.up),
                    ("1m", reading.averages[0].0),
                    ("5m", reading.averages[1].0),
                    ("15m", reading.averages[2].0),
                ]
            });
        }
        let timed = match id {
            "mpstat" | "pidstat" | "sar-dev" | "sar-tcp" => true,
            "vmstat" | "iostat" | "free" => false,
            _ => return None,
        };
        let mut source = lines(self);
        let mut header = None;
        let mut words = Vec::new();
        let row = loop {
            let (n, text) = source.next()?;
            if n >= line {
                if n != line || text.len() > 2048 {
                    return None;
                }
                break text.trim_ascii();
            }
            words.clear();
            words.extend(text.split_ascii_whitespace().take(MAX_FIELDS + 3));
            let cells = if timed {
                let Some(rest) = clock_prefix(&words) else {
                    continue;
                };
                rest
            } else {
                words.as_slice()
            };
            let Some(&first) = cells.first() else {
                continue;
            };
            let found = match id {
                "vmstat" => Table::Vmstat.is_header(cells),
                "iostat" => Table::Device.is_header(cells),
                "mpstat" => Table::LogicalCpu.is_header(cells),
                "sar-dev" => Table::Interface.is_header(cells),
                "sar-tcp" => Table::Tcp.is_header(cells),
                "pidstat" => cells.starts_with(&["UID", "PID"]),
                "free" => first == "total",
                _ => false,
            };
            if found {
                header = (cells.len() <= MAX_FIELDS && text.len() <= 2048).then(|| cells.to_vec());
            } else if (id == "sar-tcp" && numeric(first).is_none())
                || (id == "vmstat" && first == "r")
                || (id == "iostat" && matches!(first, "avg-cpu:" | "avg-cpu"))
            {
                // New sections and incomplete replacement headers invalidate
                // the preceding layout, even when their widths happen to match.
                header = None;
            }
        };
        let header = header?;
        let mut fields = Vec::with_capacity(header.len() + 1);
        let mut rest = row;
        if timed {
            words.clear();
            words.extend(row.split_ascii_whitespace().take(3));
            let count = words.len() - clock_prefix(&words)?.len();
            for &word in &words[..count] {
                rest = rest.strip_prefix(word)?.trim_ascii_start();
            }
            fields.push(("Time", row[..row.len() - rest.len()].trim_ascii_end()));
        } else if id == "free" {
            rest = rest.strip_prefix("Mem:")?.trim_ascii_start();
            fields.push(("Memory", "Mem:"));
        }
        for (i, &name) in header.iter().enumerate() {
            let value = if id == "pidstat" && name == "Command" && i + 1 == header.len() {
                // Process names can contain internal spaces.
                rest
            } else {
                rest.split_ascii_whitespace().next()?
            };
            // Source navigation can land on another header or a message
            // with exactly the same number of words as a data row.
            let valid = match (id, i, name) {
                ("mpstat", 0, _) => value == "all" || value.parse::<u32>().is_ok(),
                ("iostat" | "sar-dev", 0, _) => true,
                ("pidstat", _, "Command") => !value.is_empty(),
                ("pidstat", _, "CPU") if value == "-" => true,
                _ => numeric(value).is_some(),
            };
            if !valid {
                return None;
            }
            fields.push((name, value));
            rest = rest[value.len()..].trim_ascii_start();
        }
        rest.is_empty().then_some(fields)
    }
}
