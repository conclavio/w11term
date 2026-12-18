//! Inclusive summaries of the plotted series. An empty bucket is a gap,
//! whereas a missing device in an otherwise sampled bucket is a source change.
use super::*;
use std::io::{self, Write};
use timeline::Measure;
use w11term::diagnostic_text::markdown_literal;

const PSI_NOTE: &str = "PSI (pressure stall information) shows peaks of 10 s averages. Adjacent windows can overlap. Some means at least one task stalled. Full means all non-idle tasks stalled.";

#[derive(Clone, Copy)]
pub enum RangeNavigation {
    Peak(IntervalReview, usize),
    Back(IntervalReview),
}

impl RangeNavigation {
    fn resolve(
        self,
        window: &Window,
        current: IntervalReview,
        previous: Option<IntervalReview>,
    ) -> Option<(IntervalReview, Option<IntervalReview>)> {
        match self {
            Self::Peak(range, index) if current == range && range.inspection.full_range => {
                let a = range.inspection.baseline?;
                let b = range.inspection.selected;
                if !(a.min(b)..=a.max(b)).contains(&index) {
                    return None;
                }
                window.intervals().nth(index)?.1?;
                // Inspect a single sample. Never shrink the comparison by moving
                // one endpoint to the peak, which could itself be the baseline.
                let focus = IntervalReview {
                    inspection: Inspection {
                        selected: index,
                        baseline: None,
                        changes_only: false,
                        full_range: false,
                    },
                    sources: range.sources,
                    processes: false,
                };
                Some((focus, Some(range)))
            }
            Self::Back(range)
                if previous == Some(range) && current.inspection.baseline.is_none() =>
            {
                Some((range, None))
            }
            _ => None,
        }
    }
}

impl TerminalApp {
    pub(in crate::app::health) fn navigate_health_range(
        &mut self,
        visit: &Arc<()>,
        action: RangeNavigation,
    ) {
        let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            expanded,
            inspection,
            baseline_picker: None,
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, current) || !expanded[0] {
            return;
        }
        let view = loaded.interval_review(*inspection);
        if let Some((next, previous)) =
            action.resolve(&loaded.doc.window, view, loaded.return_range)
        {
            loaded.return_range = previous;
            *inspection = next.inspection;
            loaded.process_review = next.processes.then_some(*inspection);
            loaded.sources = next.sources;
        }
    }
}

pub(super) fn back(
    previous: Option<IntervalReview>,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(range) = previous else {
        return View::empty();
    };
    let visit = visit.clone();
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .automation_name("Back to range")
        .on_click(ctx.callback(move |_| {
            Message::Health(Action::SavedHistoryRange(
                visit.clone(),
                RangeNavigation::Back(range),
            ))
        }))
        .content(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.)
                .children((
                    FontIcon::new().glyph("\u{e72b}"),
                    TextBlock::new().text("Back to range"),
                )),
        )
}

struct Column {
    index: usize,
    age: u64,
    sampled: bool,
    time: Option<DateTime<FixedOffset>>,
    oom: Option<OomIncrease>,
}

impl Column {
    fn offset(&self) -> String {
        if self.age == 0 {
            "Latest".into()
        } else {
            format!("−{} s", self.age)
        }
    }
}

fn observed_kills(increase: OomIncrease) -> String {
    match increase.kills.get() {
        1 => "1 observed OOM kill".into(),
        n => format!("{n} observed OOM kills"),
    }
}

struct Row {
    name: String,
    median: String,
    peak: String,
    peak_column: usize,
    seen: usize,
    measure: Measure,
    readings: Vec<Option<u64>>,
}

pub(super) struct Summary {
    columns: Vec<Column>,
    rows: Vec<Row>,
    sources: Vec<String>,
}

fn value(n: u64, half: bool, measure: Measure) -> String {
    let fraction = if half { ".5" } else { "" };
    match measure {
        Measure::Count => format!("{n}{fraction}"),
        Measure::Percent => format!("{n}{fraction}%"),
        // Inputs have two decimal places. Even-sized ranges can have a
        // median halfway between consecutive hundredths of one percent.
        Measure::Pressure if half => format!("{}5%", pressure_decimal(n)),
        Measure::Pressure => pressure_percent(n),
        Measure::BytesPerSecond if n < 1024 => format!("{n}{fraction} B/s"),
        Measure::BytesPerSecond => format!("{}/s", bytes(n)),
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
        for (index, (age, slot)) in window
            .intervals()
            .enumerate()
            .skip(first)
            .take(last - first + 1)
        {
            columns.push(Column {
                index,
                age,
                sampled: slot.is_some(),
                time: slot.and_then(|s| s.last_sampled_at),
                oom: slot.and_then(|s| s.oom_increase),
            });
            slots.push(slot.map(Arc::as_ref));
        }
        let mut rows = Vec::new();
        let mut sources = Vec::new();
        let mut add = |name: &str, measure: Measure, read: &dyn Fn(&Slot) -> Option<u64>| {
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
                median: value(a.midpoint(b), (a ^ b) & 1 != 0, measure),
                peak: value(peak, false, measure),
                peak_column,
                seen,
                measure,
                readings,
            });
        };
        add("CPU", Measure::Percent, &|s| s.total.map(u64::from));
        if let Some(id) = charted.core {
            add(&format!("CPU {id}"), Measure::Percent, &|s| {
                s.cores.get(&id).copied().map(u64::from)
            });
        }
        add("RAM", Measure::Percent, &|s| s.memory.ram.map(u64::from));
        if let Some(resource) = charted.stalls {
            for i in resource.metrics() {
                add(
                    &format!("PSI {}", pressure::METRICS[i]),
                    Measure::Pressure,
                    &|s| s.pressure[i].map(u64::from),
                );
            }
        }
        if let Some(id) = charted.link {
            sources.push(link_title(id, &display(&String::from_utf8_lossy(&id.name))));
            add("RX", Measure::BytesPerSecond, &|s| {
                Some(s.network.get(id)?.0)
            });
            add("TX", Measure::BytesPerSecond, &|s| {
                Some(s.network.get(id)?.1)
            });
            for (name, read) in PACKET_COUNTERS {
                add(name, Measure::Count, &|s| {
                    s.packet_problem_peaks.get(id).copied().map(read)
                });
            }
        }
        if let Some(id) = charted.disk {
            sources.push(disk_title(id, &display(&String::from_utf8_lossy(&id.name))));
            add("Read", Measure::BytesPerSecond, &|s| {
                Some(s.block.get(id)?.read_bytes_per_second)
            });
            add("Write", Measure::BytesPerSecond, &|s| {
                Some(s.block.get(id)?.write_bytes_per_second)
            });
        }
        Some(Self {
            columns,
            rows,
            sources,
        })
    }

    fn incidents(&self) -> impl Iterator<Item = (&Column, OomIncrease)> {
        self.columns.iter().filter_map(|c| Some((c, c.oom?)))
    }

    fn largest_oom(&self) -> Option<(&Column, OomIncrease)> {
        // Columns are chronological. Prefer the latest occurrence on ties.
        self.incidents().max_by_key(|(_, increase)| increase.kills)
    }

    fn has_pressure(&self) -> bool {
        self.rows.iter().any(|row| row.measure == Measure::Pressure)
    }

    fn has_packet_peaks(&self) -> bool {
        self.rows.iter().any(|row| row.measure == Measure::Count)
    }

    fn title(&self) -> String {
        let count = self.columns.iter().filter(|c| c.sampled).count();
        format!("Plotted range · {count} of {} sampled", self.columns.len())
    }

    fn timing(&self, row: &Row) -> String {
        let peak = &self.columns[row.peak_column];
        interval_label(peak.age, peak.time)
    }

    pub(super) fn view(
        &self,
        review: IntervalReview,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let grid = || {
            Grid::new().column_spacing(6.).columns([
                GridLength::Star(0.8),
                GridLength::Star(1.1),
                GridLength::Star(1.1),
                GridLength::Pixel(39.),
            ])
        };
        let title = self.title();
        let oom = self
            .largest_oom()
            .map_or_else(View::empty, |(column, increase)| {
                let visit = visit.clone();
                let index = column.index;
                let timing = interval_label(column.age, column.time);
                let text = format!(
                    "Largest OOM increase · {} · {}",
                    increase.kills,
                    column.offset()
                );
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .padding(0.)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .automation_name("Inspect largest OOM increase in range")
                    .on_click(ctx.callback(move |_| {
                        Message::Health(Action::SavedHistoryRange(
                            visit.clone(),
                            RangeNavigation::Peak(review, index),
                        ))
                    }))
                    .content(
                        caption(&text)
                            .foreground(Color::rgb(255, 207, 118))
                            .tooltip_with(title_tools::below(timing)),
                    )
            });
        if self.rows.is_empty() {
            return StackPanel::new().children((
                caption(&title),
                oom,
                caption("No matching plotted readings."),
            ));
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
            let visit = visit.clone();
            let index = peak.index;
            let offset = peak.offset();
            let label = format!(
                "{} · Median {} · Peak {} · {} · Seen {}",
                r.name, r.median, r.peak, timing, count
            );
            let cell = |s: &str| caption(s).foreground(Color::rgb(226, 231, 238));
            KeyedView::new(
                r.name.clone(),
                Border::new().automation_name(label).content(
                    grid().children((
                        cell(&r.name),
                        cell(&r.median).grid_column(1),
                        Button::new()
                            .grid_column(2)
                            .style(ButtonStyle::Subtle)
                            .padding(0.)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Left)
                            .automation_name(format!("Inspect {} peak in range", r.name))
                            .on_click(ctx.callback(move |_| {
                                Message::Health(Action::SavedHistoryRange(
                                    visit.clone(),
                                    RangeNavigation::Peak(review, index),
                                ))
                            }))
                            .content(StackPanel::new().children((
                                cell(&r.peak).foreground(Color::rgb(255, 207, 118)),
                                caption(&offset).tooltip_with(title_tools::below(timing)),
                            ))),
                        cell(&count).grid_column(3),
                    )),
                ),
            )
        });
        StackPanel::new().spacing(4.).children((
            caption(&title),
            oom,
            header,
            StackPanel::new().spacing(3.).keyed_children(rows),
            caption("Select a peak to inspect its interval · Times relative to latest"),
        ))
    }

    // Use only local metric labels, relative offsets and numeric values.
    // The local source labels and wall clock belong in the export alone.
    pub(super) fn append_review(&self, lines: &mut Vec<String>) {
        lines.push(self.title());
        let has_oom = self.incidents().next().is_some();
        if has_oom {
            lines.push("Observed OOM kill increases can span a gap in sampling.".into());
        }
        if self.rows.is_empty() {
            lines.push("No matching plotted readings.".into());
            if !has_oom {
                return;
            }
        } else {
            lines.push("Interval peaks in chronological order. A dash means unavailable. Each series tracks the same source across the range.".into());
        }
        if self.has_pressure() {
            lines.push(PSI_NOTE.into());
        }
        if self.has_packet_peaks() {
            lines.push(PACKET_NOTE.into());
        }
        for (i, column) in self.columns.iter().enumerate() {
            if !column.sampled {
                lines.push(format!("Gap · {} s before latest", column.age));
                continue;
            }
            if column.oom.is_none() && self.rows.iter().all(|r| r.readings[i].is_none()) {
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
                        Some(n) if row.measure == Measure::BytesPerSecond => format!("{n} B/s"),
                        Some(n) => value(n, false, row.measure),
                        None => "–".into(),
                    };
                    format!("{} {reading}", row.name)
                })
                .chain(column.oom.map(observed_kills))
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
        if self.has_pressure() {
            writeln!(output, "{PSI_NOTE}\n")?;
        }
        if self.has_packet_peaks() {
            writeln!(output, "{PACKET_NOTE}\n")?;
        }
        for source in &self.sources {
            writeln!(output, "- {}", markdown_literal(source))?;
        }
        if self.incidents().next().is_some() {
            writeln!(
                output,
                "\nObserved OOM kill increases can span a gap in sampling.\n"
            )?;
            for (column, increase) in self.incidents() {
                write!(
                    output,
                    "- {} · {}",
                    observed_kills(increase),
                    interval_label(column.age, column.time)
                )?;
                if let Some(range) = increase.range() {
                    write!(output, " · {}", inventory::range_label(range))?;
                }
                writeln!(output)?;
            }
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
    fn oom_events_stay_within_both_markers_even_when_all_curves_are_flat() {
        let mut history = History::default();
        let start = Instant::now();
        let time = DateTime::parse_from_rfc3339("2026-01-01T00:07:00Z").unwrap();
        // The largest increase in the file is beyond the markers. Two equal
        // increases straddle a gap, with quiet endpoints in the selected range.
        for (i, kills) in [(0, 0), (1, 3), (3, 3), (4, 0), (5, 99)] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(Some(50), std::iter::empty(), MemoryUsage::default());
            let slot = history.current_slot().unwrap();
            let at = time + chrono::Duration::seconds(i64::from(i) * 5);
            let before = at - chrono::Duration::seconds(5);
            slot.last_sampled_at = Some(at);
            slot.oom_increase = OomIncrease::observe(Some(kills), [before; 2], [at; 2]);
        }
        let window = history.window();
        let mut selection = inspect();
        for (a, b) in [(SLOTS - 6, SLOTS - 2), (SLOTS - 2, SLOTS - 6)] {
            selection.baseline = Some(a);
            selection.selected = b;
            let range = Summary::new(&window, selection, &Charted::default()).unwrap();
            assert!(range.rows.is_empty());
            let (column, largest) = range.largest_oom().unwrap();
            assert_eq!(column.index, SLOTS - 3);
            assert_eq!(largest.kills.get(), 3);
            let review = review_evidence(&window, selection, false, Charted::default()).unwrap();
            assert!(
                review.contains("Range · 20 s before latest [interval:20] · 3 observed OOM kills")
            );
            assert!(review.contains("Gap · 15 s before latest"));
            assert!(
                review.contains("Range · 10 s before latest [interval:10] · 3 observed OOM kills")
            );
            assert!(!review.contains("99 observed") && !review.contains("2026"));
            assert!(!review.contains(PACKET_NOTE));
            let mut export = Vec::new();
            range.write(&mut export).unwrap();
            let markdown = String::from_utf8(export).unwrap();
            assert_eq!(markdown.matches("3 observed OOM kills").count(), 2);
            assert!(markdown.contains(&inventory::range_label(largest.range().unwrap())));
            assert!(!markdown.contains("99 observed"));
        }
        selection.baseline = Some(SLOTS - 6);
        selection.selected = SLOTS - 6;
        let range = Summary::new(&window, selection, &Charted::default()).unwrap();
        assert!(range.largest_oom().is_none());
        let review = review_evidence(&window, selection, false, Charted::default()).unwrap();
        assert!(!review.contains("OOM"));
        selection.selected = SLOTS - 5;
        let review = review_evidence(&window, selection, false, Charted::default()).unwrap();
        assert_eq!(review.matches("3 observed OOM kills").count(), 1);
    }

    #[test]
    fn packet_ranges_use_independent_peaks_and_skip_unmeasured_and_replaced_links() {
        let mut history = History::default();
        let start = Instant::now();
        let id = network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 2,
        };
        for i in [0, 1, 3, 4] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(Some(0), std::iter::empty(), MemoryUsage::default());
            let slot = history.current_slot().unwrap();
            let mut key = id.clone();
            if i == 4 {
                key.index = 3;
            }
            slot.network.insert(key.clone(), (0, 0));
            if i != 0 {
                slot.packet_problem_peaks.insert(
                    key,
                    PacketProblems {
                        receive_errors: match i {
                            1 => 0,
                            3 => 5,
                            _ => 999,
                        },
                        transmit_drops: if i == 1 { 9 } else { 0 },
                        ..Default::default()
                    },
                );
            }
        }
        let charted = Charted {
            link: Some(&id),
            ..Default::default()
        };
        let range = Summary::new(&history.window(), inspect(), &charted).unwrap();
        let rx = range.rows.iter().find(|r| r.name == "RX errors").unwrap();
        assert_eq!(rx.readings, [None, Some(0), None, Some(5), None]);
        assert_eq!((&*rx.median, &*rx.peak, rx.peak_column), ("2.5", "5", 3));
        let tx = range.rows.iter().find(|r| r.name == "TX drops").unwrap();
        assert_eq!((&*tx.median, &*tx.peak, tx.peak_column), ("4.5", "9", 1));
        let mut text = Vec::new();
        range.write(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains("| RX errors | 2.5 | 5 | 5 s before latest"));
        assert!(text.contains(PACKET_NOTE));
        let mut lines = Vec::new();
        range.append_review(&mut lines);
        let evidence = lines.join("\n");
        assert!(evidence.contains("RX errors –") && evidence.contains("TX drops 9"));
        assert!(!evidence.contains("eth0") && !evidence.contains("999"));
    }

    #[test]
    fn peak_focus_round_trips_the_chart_and_rejects_stale_or_missing_columns() {
        let mut history = History::default();
        let start = Instant::now();
        for i in [0, 1, 3, 4, 5] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(Some(80), std::iter::empty(), MemoryUsage::default());
        }
        let window = history.window();
        let mut range = IntervalReview::for_core(7);
        range.inspection = inspect();
        let mut changed = range;
        changed.sources.core = Some(0);
        for index in [SLOTS - 6, SLOTS - 4, SLOTS] {
            assert!(
                RangeNavigation::Peak(range, index)
                    .resolve(&window, range, None)
                    .is_none()
            );
        }
        let peak = RangeNavigation::Peak(range, SLOTS - 5);
        assert!(peak.resolve(&window, changed, None).is_none());
        let (mut focus, previous) = peak.resolve(&window, range, None).unwrap();
        assert_eq!(focus.inspection.selected, SLOTS - 5);
        assert!(focus.inspection.baseline.is_none());
        assert!(!focus.inspection.full_range && !focus.inspection.changes_only);
        focus.sources = changed.sources;
        let back = RangeNavigation::Back(range);
        assert!(back.resolve(&window, focus, None).is_none());
        assert!(back.resolve(&window, focus, previous) == Some((range, None)));
    }

    #[test]
    fn pressure_range_respects_the_plot_filter_and_half_hundredths() {
        let mut history = History::default();
        let start = Instant::now();
        for (i, points) in [(0, 0), (1, 2), (3, 1), (4, 0)] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(
                Some(30),
                std::iter::empty(),
                MemoryUsage {
                    ram: None,
                    swap: None,
                },
            );
            let slot = history.current_slot().unwrap();
            slot.pressure = [
                Some(0),
                Some(500),
                None,
                Some(points),
                (i != 3).then_some(0),
            ];
        }
        let window = history.window();
        let mut charted = Charted::default();
        for stalls in [None, Some(timeline::Stalls::Memory)] {
            charted.stalls = stalls;
            let summary = Summary::new(&window, inspect(), &charted).unwrap();
            assert!(summary.rows.is_empty());
            let mut lines = Vec::new();
            summary.append_review(&mut lines);
            assert!(!lines.join("\n").contains("PSI"));
        }
        charted.stalls = Some(timeline::Stalls::Io);
        let summary = Summary::new(&window, inspect(), &charted).unwrap();
        assert_eq!(summary.rows.len(), 2);
        let some = &summary.rows[0];
        assert_eq!(
            (&*some.name, &*some.median, &*some.peak, some.peak_column),
            ("PSI I/O some", "0.005%", "0.02%", 1)
        );
        assert_eq!(summary.rows[1].seen, 3);
        let mut lines = Vec::new();
        summary.append_review(&mut lines);
        let review = lines.join("\n");
        assert!(review.contains("PSI I/O some 0.01% · PSI I/O full –"));
        assert!(!review.contains("Memory"));
        let mut markdown = Vec::new();
        summary.write(&mut markdown).unwrap();
        let markdown = String::from_utf8(markdown).unwrap();
        assert!(markdown.contains(PSI_NOTE));
        assert!(markdown.contains("| PSI I/O some | 0.005% | 0.02% |"));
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
            stalls: None,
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
            assert_eq!(summary.columns[cpu.peak_column].index, SLOTS - 2);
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
