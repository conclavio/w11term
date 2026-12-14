//! Inclusive summaries of the plotted series. An empty bucket is a gap,
//! whereas a missing device in an otherwise sampled bucket is a source change.
use super::*;
use std::io::{self, Write};
use w11term::diagnostic_text::markdown_literal;

struct Column {
    age: u64,
    sampled: bool,
    time: Option<DateTime<FixedOffset>>,
}

struct Row {
    name: String,
    median: String,
    peak: String,
    peak_column: usize,
    seen: usize,
    percent: bool,
    readings: Vec<Option<u64>>,
}

pub(super) struct Summary {
    columns: Vec<Column>,
    rows: Vec<Row>,
    sources: Vec<String>,
}

fn value(n: u64, half: bool, percent: bool) -> String {
    let fraction = if half { ".5" } else { "" };
    if percent {
        format!("{n}{fraction}%")
    } else if n < 1024 {
        format!("{n}{fraction} B/s")
    } else {
        format!("{}/s", bytes(n))
    }
}

impl Summary {
    pub(super) fn new(
        window: &Window,
        inspection: Inspection,
        charted: &Charted<'_>,
    ) -> Option<Self> {
        if !inspection.full_range {
            return None;
        }
        let baseline = inspection.baseline?;
        let first = baseline.min(inspection.selected);
        let last = baseline.max(inspection.selected);
        if last >= SLOTS {
            return None;
        }
        let mut columns = Vec::new();
        let mut slots = Vec::new();
        for (age, slot) in window.intervals().skip(first).take(last - first + 1) {
            columns.push(Column {
                age,
                sampled: slot.is_some(),
                time: slot.and_then(|s| s.last_sampled_at),
            });
            slots.push(slot.map(Arc::as_ref));
        }
        let mut rows = Vec::new();
        let mut sources = Vec::new();
        let mut add = |name: &str, percent: bool, read: &dyn Fn(&Slot) -> Option<u64>| {
            let readings: Vec<_> = slots.iter().map(|slot| slot.and_then(read)).collect();
            let mut points: Vec<_> = readings
                .iter()
                .enumerate()
                .filter_map(|(index, value)| Some(((*value)?, index)))
                .collect();
            points.sort_unstable();
            let Some(&(peak, peak_column)) = points.last() else {
                return;
            };
            let seen = points.len();
            if inspection.changes_only
                && points[0].0 == peak
                && seen == slots.iter().flatten().count()
            {
                return;
            }
            let a = points[(seen - 1) / 2].0;
            let b = points[seen / 2].0;
            rows.push(Row {
                name: name.into(),
                median: value(a.midpoint(b), (a ^ b) & 1 != 0, percent),
                peak: value(peak, false, percent),
                peak_column,
                seen,
                percent,
                readings,
            });
        };
        add("CPU", true, &|s| s.total.map(u64::from));
        if let Some(id) = charted.core {
            add(&format!("CPU {id}"), true, &|s| {
                s.cores.get(&id).copied().map(u64::from)
            });
        }
        add("RAM", true, &|s| s.memory.ram.map(u64::from));
        if let Some(id) = charted.link {
            sources.push(link_title(id, &display(&String::from_utf8_lossy(&id.name))));
            add("RX", false, &|s| Some(s.network.get(id)?.0));
            add("TX", false, &|s| Some(s.network.get(id)?.1));
        }
        if let Some(id) = charted.disk {
            sources.push(disk_title(id, &display(&String::from_utf8_lossy(&id.name))));
            add("Read", false, &|s| {
                Some(s.block.get(id)?.read_bytes_per_second)
            });
            add("Write", false, &|s| {
                Some(s.block.get(id)?.write_bytes_per_second)
            });
        }
        Some(Self {
            columns,
            rows,
            sources,
        })
    }

    fn title(&self) -> String {
        let count = self.columns.iter().filter(|c| c.sampled).count();
        format!("Plotted range · {count} of {} sampled", self.columns.len())
    }

    fn timing(&self, row: &Row) -> String {
        let peak = &self.columns[row.peak_column];
        interval_label(peak.age, peak.time)
    }

    pub(super) fn view(&self) -> View {
        let grid = || {
            Grid::new().column_spacing(6.).columns([
                GridLength::Star(0.8),
                GridLength::Star(1.1),
                GridLength::Star(1.1),
                GridLength::Pixel(39.),
            ])
        };
        let title = self.title();
        if self.rows.is_empty() {
            return StackPanel::new()
                .children((caption(&title), caption("No matching plotted readings.")));
        }
        let header = grid().children((
            caption("Metric"),
            caption("Median").grid_column(1),
            caption("Peak").grid_column(2),
            caption("Seen").grid_column(3),
        ));
        let rows = self.rows.iter().map(|r| {
            let count = format!("{}/{}", r.seen, self.columns.len());
            let timing = self.timing(r);
            let peak = &self.columns[r.peak_column];
            let offset = if peak.age == 0 {
                "Latest".into()
            } else {
                format!("−{} s", peak.age)
            };
            let label = format!(
                "{} · Median {} · Peak {} · {} · Seen {}",
                r.name, r.median, r.peak, timing, count
            );
            let cell = |s: &str| caption(s).foreground(Color::rgb(226, 231, 238));
            KeyedView::new(
                r.name.clone(),
                Border::new()
                    .automation_name(label)
                    .content(grid().children((
                        cell(&r.name),
                        cell(&r.median).grid_column(1),
                        StackPanel::new().grid_column(2).children((
                            cell(&r.peak).foreground(Color::rgb(255, 207, 118)),
                            caption(&offset).tooltip_with(title_tools::below(timing)),
                        )),
                        cell(&count).grid_column(3),
                    ))),
            )
        });
        StackPanel::new().spacing(4.).children((
            caption(&title),
            header,
            StackPanel::new().spacing(3.).keyed_children(rows),
            caption("Median of measured peaks · Times relative to latest"),
        ))
    }

    // Use only local metric labels, relative offsets and numeric values.
    // The local source labels and wall clock belong in the export alone.
    pub(super) fn append_review(&self, lines: &mut Vec<String>) {
        lines.push(self.title());
        if self.rows.is_empty() {
            lines.push("No matching plotted readings.".into());
            return;
        }
        lines.push("Interval peaks in chronological order. A dash means unavailable. Each series tracks the same source across the range.".into());
        for (i, column) in self.columns.iter().enumerate() {
            if !column.sampled {
                lines.push(format!("Gap · {} s before latest", column.age));
                continue;
            }
            if self.rows.iter().all(|r| r.readings[i].is_none()) {
                lines.push(format!(
                    "No matching values · {} s before latest",
                    column.age
                ));
                continue;
            }
            let metrics = self
                .rows
                .iter()
                .map(|row| {
                    let reading = match row.readings[i] {
                        Some(n) if row.percent => format!("{n}%"),
                        Some(n) => format!("{n} B/s"),
                        None => "–".into(),
                    };
                    format!("{} {reading}", row.name)
                })
                .collect::<Vec<_>>();
            lines.push(format!(
                "Range · {} · {}",
                review_offset(column.age),
                metrics.join(" · ")
            ));
        }
    }

    pub(super) fn write(&self, output: &mut impl Write) -> io::Result<()> {
        writeln!(output, "## {}\n", self.title())?;
        writeln!(
            output,
            "Median and highest interval peaks, excluding gaps. Ties show the latest occurrence.\n"
        )?;
        for source in &self.sources {
            writeln!(output, "- {}", markdown_literal(source))?;
        }
        if self.rows.is_empty() {
            return writeln!(output, "\nNo matching plotted readings.\n");
        }
        writeln!(
            output,
            "\n| Metric | Median | Peak | Peak interval | Seen |"
        )?;
        writeln!(output, "|---|---:|---:|---|---:|")?;
        for r in &self.rows {
            writeln!(
                output,
                "| {} | {} | {} | {} | {}/{} |",
                r.name,
                r.median,
                r.peak,
                self.timing(r),
                r.seen,
                self.columns.len()
            )?;
        }
        writeln!(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect() -> Inspection {
        Inspection {
            selected: SLOTS - 1,
            baseline: Some(SLOTS - 5),
            changes_only: true,
            full_range: true,
        }
    }

    #[test]
    fn changes_keep_transient_peaks_and_source_gaps_in_either_direction() {
        let mut history = History::default();
        let start = Instant::now();
        let disks = [11, 12].map(|sequence| disk::Device {
            name: b"nvme0n1".to_vec(),
            number: (259, 2),
            sequence,
        });
        let mut focus = Charted {
            core: Some(12),
            disk: Some(&disks[0]),
            link: None,
        };
        for (i, cpu) in [(0, 0), (1, 99), (3, 99), (4, 0)] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(
                Some(cpu),
                [(12, 50)].into_iter(),
                MemoryUsage {
                    ram: Some(20),
                    swap: None,
                },
            );
            let slot = history.current_slot().unwrap();
            slot.block.insert(
                disks[usize::from(i > 1)].clone(),
                BlockIoUsage {
                    read_bytes_per_second: if i > 1 { 1 } else { u64::MAX },
                    write_bytes_per_second: u64::from(i % 2),
                    busy_percent: 50,
                    timing: BlockIoTiming::default(),
                },
            );
        }
        let window = history.window();
        let mut inspection = inspect();
        for (a, b) in [(SLOTS - 5, SLOTS - 1), (SLOTS - 1, SLOTS - 5)] {
            inspection.baseline = Some(a);
            inspection.selected = b;
            let summary = Summary::new(&window, inspection, &focus).unwrap();
            assert_eq!(summary.title(), "Plotted range · 4 of 5 sampled");
            assert_eq!(summary.rows.len(), 3);
            let cpu = &summary.rows[0];
            assert_eq!(
                (&*cpu.name, &*cpu.median, &*cpu.peak, cpu.peak_column),
                ("CPU", "49.5%", "99%", 3)
            );
            let read = &summary.rows[1];
            assert_eq!(read.seen, 2);
            assert_eq!(read.median, format!("{}/s", bytes(u64::MAX)));
            assert_eq!(summary.rows[2].median, "0.5 B/s");
            let mut text = Vec::new();
            summary.write(&mut text).unwrap();
            let text = String::from_utf8(text).unwrap();
            assert!(text.contains("| CPU | 49.5% | 99% | 5 s before latest"));
            assert!(text.contains("Sequence 11") && !text.contains("Sequence 12"));
            assert!(!text.contains("RAM") && !text.contains("CPU 12"));
        }
        focus.disk = Some(&disks[1]);
        assert_eq!(
            Summary::new(&window, inspection, &focus).unwrap().rows[1].median,
            "1 B/s"
        );
        inspection.changes_only = false;
        assert_eq!(
            Summary::new(&window, inspection, &focus)
                .unwrap()
                .rows
                .len(),
            5
        );
    }

    #[test]
    fn range_needs_a_pin_and_explicit_opt_in_and_never_invents_a_measurement() {
        let window = History::default().window();
        let chart = Charted::default();
        let mut inspection = inspect();
        assert!(
            Summary::new(&window, inspection, &chart)
                .unwrap()
                .rows
                .is_empty()
        );
        inspection.full_range = false;
        assert!(Summary::new(&window, inspection, &chart).is_none());
        inspection.full_range = true;
        inspection.baseline = None;
        assert!(Summary::new(&window, inspection, &chart).is_none());
        inspection.baseline = Some(SLOTS);
        assert!(Summary::new(&window, inspection, &chart).is_none());
    }
}
