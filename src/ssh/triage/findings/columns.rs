use super::{Sample, Table, clock_prefix, lines, numeric};

mod kernel;
mod top;

const MAX_FIELDS: usize = 64;

pub type Fields<'a> = Vec<(&'a str, &'a str)>;

// Read the layout in force at the selected physical line. Different versions
// of the same utility can add, remove or reorder columns even within a report.
impl Sample {
    pub fn reading_columns(&self, line: usize) -> Option<Fields<'_>> {
        self.reading_columns_at([line]).pop()?
    }

    /// Read several rows in ascending line order. A header can be far above its
    /// rows, so a timeline must not search for it again at every reading.
    pub fn reading_columns_at(
        &self,
        selected: impl IntoIterator<Item = usize>,
    ) -> Vec<Option<Fields<'_>>> {
        let id = self.id.as_str();
        let timed = match id {
            _ if self.fallback_source().is_some() => None,
            "mpstat" | "pidstat" | "sar-dev" | "sar-tcp" => Some(true),
            "vmstat" | "iostat" | "free" => Some(false),
            _ => None,
        };
        let selected = selected.into_iter();
        let Some(timed) = timed else {
            return selected.map(|line| self.snapshot_columns(line)).collect();
        };
        let mut source = lines(self).peekable();
        let mut header = None::<Vec<&str>>;
        let mut words = Vec::new();
        selected
            .map(|line| {
                // Leave the selected row in place. It can itself be a header
                // for the rows that follow.
                while let Some((_, text)) = source.next_if(|&(n, _)| n < line) {
                    words.clear();
                    words.extend(text.split_ascii_whitespace().take(MAX_FIELDS + 3));
                    let cells = if timed {
                        clock_prefix(&words).unwrap_or_default()
                    } else {
                        words.as_slice()
                    };
                    update_header(id, text, cells, &mut header);
                }
                let &(n, text) = source.peek()?;
                if n != line || text.len() > 2048 {
                    return None;
                }
                row_fields(id, timed, header.as_ref()?, text.trim_ascii())
            })
            .collect()
    }

    /// Kernel counters, uptime and top have a layout of their own.
    fn snapshot_columns(&self, line: usize) -> Option<Fields<'_>> {
        if let Some(source) = self.fallback_source() {
            return kernel::reading(source, self.complete_fallback()?, line);
        }
        match self.id.as_str() {
            "top" => self
                .top_rows()
                .find(|row| row.line == line)
                .map(|row| row.columns),
            "uptime" => {
                let reading = super::uptime_reading(self)?;
                (line == reading.line).then(|| {
                    vec![
                        ("Time", reading.clock),
                        ("Up", reading.up),
                        ("1m", reading.averages[0].0),
                        ("5m", reading.averages[1].0),
                        ("15m", reading.averages[2].0),
                    ]
                })
            }
            _ => None,
        }
    }
}

fn update_header<'a>(id: &str, text: &str, cells: &[&'a str], header: &mut Option<Vec<&'a str>>) {
    let Some(&first) = cells.first() else {
        return;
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
        *header = (cells.len() <= MAX_FIELDS && text.len() <= 2048).then(|| cells.to_vec());
    } else if (id == "sar-tcp" && numeric(first).is_none())
        || (id == "vmstat" && first == "r")
        || (id == "iostat" && matches!(first, "avg-cpu:" | "avg-cpu"))
    {
        // New sections and incomplete replacement headers invalidate
        // the preceding layout, even when their widths happen to match.
        *header = None;
    }
}

fn row_fields<'a>(id: &str, timed: bool, header: &[&'a str], row: &'a str) -> Option<Fields<'a>> {
    let mut fields = Vec::with_capacity(header.len() + 1);
    let mut rest = row;
    if timed {
        let words: Vec<_> = row.split_ascii_whitespace().take(3).collect();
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
