//! Move between observed rows of a single finding, independently of the
//! adjacent physical lines (which may describe other CPUs or devices).
use super::*;
use w11term::triage_comparison::{ColumnComparison, Intervals};

mod peers;
use peers::Peers;
mod matching;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) enum TablePosition {
    Pair(PinnedPair),
    Ranking(Arc<peers::RankingPosition>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Position {
    interval: usize,
    line: usize,
}

// Keep only local positions. Rebuild the series from the conversation's
// original report so a link never retains the raw rows or the process name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct PinnedPair {
    sample: usize,
    anchor: Focus,
    baseline: Position,
    current: Position,
}

impl PinnedPair {
    pub(in crate::app) fn is_current(self, sample: usize, focus: Focus) -> bool {
        self.sample == sample && Focus::Stdout(self.current.line) == focus
    }

    fn resolve(self, panel: &Panel) -> Option<(Cursor, TriageResource, TriageMetric)> {
        let (report, ..) = panel.report_selection()?;
        let (mut cursor, resource, metric) = match self.anchor {
            Focus::Finding { index, .. } => {
                let finding = report.findings.get(index)?;
                let timeline = Arc::new(FindingTimeline::new(report, self.sample, index)?);
                (
                    Cursor::from_timeline(
                        self.anchor,
                        &timeline,
                        self.current.interval,
                        Some(self.current.line),
                        &report.collection.samples.get(self.sample)?.id,
                    )?,
                    finding.resource,
                    finding.metric()?,
                )
            }
            Focus::Stdout(peak) => {
                // This PID may have ranked only at the selected second.
                let process = processes::Process::from_pidstat_line(report, peak)?;
                (
                    Cursor::process(process.history(report, self.sample)?),
                    TriageResource::Cpu,
                    process.cpu_metric()?,
                )
            }
            Focus::Stderr(_) => return None,
        };
        cursor.selected = cursor.rows.iter().position(|row| *row == self.current)?;
        cursor.pinned = Some(cursor.rows.iter().position(|row| *row == self.baseline)?);
        (self.current != self.baseline).then_some((cursor, resource, metric))
    }
}

impl Panel {
    pub(in crate::app) fn active_pair(&self) -> Option<PinnedPair> {
        let (_, index, _) = self.report_selection()?;
        self.source.as_ref()?.pair(index)
    }

    pub(in crate::app) fn restore_pinned_pair(&mut self, pair: PinnedPair) -> bool {
        let Some((cursor, resource, metric)) = pair.resolve(self) else {
            return false;
        };
        self.resource = resource;
        self.select_sample(pair.sample, Some(Focus::Stdout(cursor.line())));
        let Some(source) = &mut self.source else {
            return false;
        };
        source.mark_reading(Some(metric));
        source.cursor = Some(Box::new(cursor));
        true
    }
}

pub(super) struct Cursor {
    finding: Option<Focus>,
    peers: Option<Peers>,
    tasks: Option<matching::Tasks>,
    plot: compare::interval_chart::ReadingPlot,
    rows: Arc<[Position]>,
    labels: Option<Vec<String>>,
    selected: usize,
    peak: usize,
    pinned: Option<usize>,
    feedback: Option<&'static str>,
}

impl Cursor {
    pub(super) fn from_timeline(
        anchor: Focus,
        timeline: &Arc<FindingTimeline>,
        interval: usize,
        resource_line: Option<usize>,
        probe: &str,
    ) -> Option<Self> {
        let series = match resource_line {
            Some(line) => timeline.series_for_line(line)?,
            None => timeline.series()?,
        };
        let mut cursor = Self::new(anchor, &series, interval, probe)?;
        if let Intervals::Metric(metric) = &series {
            cursor.peers = Peers::new(timeline, probe, metric.format());
        }
        Some(cursor)
    }

    pub(super) fn new(
        anchor: Focus,
        series: &Intervals<'_>,
        interval: usize,
        probe: &str,
    ) -> Option<Self> {
        let Intervals::Metric(metric) = series else {
            return None;
        };
        let observations = &metric.observations;
        let selected = observations.iter().position(|r| r.interval == interval)?;
        let peak = observations.iter().position(|r| r.peak)?;
        let labels = (observations.len() <= compare::MAX_INLINE_INTERVALS).then(|| {
            observations
                .iter()
                .map(|r| format!("Interval {} · {}", r.interval, metric.value_label(r.value)))
                .collect()
        });
        let rows = observations
            .iter()
            .map(|r| Position {
                interval: r.interval,
                line: r.stdout_line,
            })
            .collect();
        Some(Self {
            finding: Some(anchor),
            peers: None,
            tasks: None,
            plot: compare::interval_chart::ReadingPlot::measurement(probe, series)?,
            rows,
            labels,
            selected,
            peak,
            pinned: None,
            feedback: None,
        })
    }

    pub(super) fn process(history: processes::History) -> Self {
        let plot = compare::interval_chart::ReadingPlot::process(&history);
        let labels = (history.rows.len() <= compare::MAX_INLINE_INTERVALS).then(|| {
            history
                .rows
                .iter()
                .map(|r| format!("Interval {} · {:.1}% CPU", r.interval, r.cpu))
                .collect()
        });
        let rows = history
            .rows
            .into_iter()
            .map(|r| Position {
                interval: r.interval,
                line: r.line,
            })
            .collect();
        Self {
            finding: None,
            peers: None,
            tasks: None,
            plot,
            rows,
            labels,
            selected: history.selected,
            peak: history.peak,
            pinned: None,
            feedback: None,
        }
    }

    pub(super) fn finding(&self) -> Option<Focus> {
        self.finding
    }

    pub(super) fn line(&self) -> usize {
        self.rows[self.selected].line
    }

    pub(super) fn interval(&self) -> usize {
        self.rows[self.selected].interval
    }

    fn view(&self, source: &Selection, ctx: &ViewContext<TerminalApp>) -> View {
        let controls = self.controls(source, ctx);
        let rows = self.rows.clone();
        let owner = Arc::downgrade(&source.starts);
        let from = source.focus;
        let pick = ctx.callback(move |interval: Option<usize>| {
            let Some(index) =
                interval.and_then(|n| rows.binary_search_by_key(&n, |r| r.interval).ok())
            else {
                return Message::ControlIdle;
            };
            message(Action::StepSource(Step {
                owner: owner.clone(),
                from,
                destination: Destination::Reading(index),
            }))
        });
        let pinned = self.pinned.map(|i| self.rows[i].interval);
        let chart = self.plot.view(self.interval(), pinned, &pick);
        StackPanel::new().spacing(4.0).children((chart, controls))
    }

    fn controls(&self, source: &Selection, ctx: &ViewContext<TerminalApp>) -> View {
        let count = self.rows.len();
        if count < 2 {
            return View::empty();
        }
        let selected = self.selected;
        let owner = Arc::downgrade(&source.starts);
        let from = source.focus;
        let jump = ctx.callback(move |index: usize| {
            if index == selected || index >= count {
                return Message::ControlIdle;
            }
            message(Action::StepSource(Step {
                owner: owner.clone(),
                from,
                destination: Destination::Reading(index),
            }))
        });
        let button = |label: &'static str, glyph: &'static str, index: usize| {
            let jump = jump.clone();
            title_tools::button(label)
                .is_enabled(index != selected && index < count)
                .on_click(move || {
                    let _ = jump.call(index);
                })
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        let pick = jump.clone();
        let selector: View = if let Some(labels) = &self.labels {
            ComboBox::new()
                .automation_name("Report interval")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .items_source(labels.iter().cloned())
                .selected_index(selected)
                .on_selection_changed(move |index: Option<usize>| {
                    if let Some(index) = index {
                        let _ = pick.call(index);
                    }
                })
                .into()
        } else {
            // Limit the number of native controls on long imported captures.
            // Only observed rows have a reading number. The heading retains
            // the actual interval number, including any intervening gaps.
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    TextBlock::new()
                        .text("Reading")
                        .vertical_alignment(VerticalAlignment::Center),
                    NumberBox::new()
                        .automation_name("Go to report reading")
                        .width(96.0)
                        .minimum(1.0)
                        .maximum(count as f64)
                        .value(Some((selected + 1) as f64))
                        .on_value_changed(move |value: Option<f64>| {
                            if let Some(n) = value {
                                let _ = pick.call((n.round() as usize).clamp(1, count) - 1);
                            }
                        })
                        .tooltip_with(title_tools::below("Enter a reading number and press Enter")),
                    TextBlock::new()
                        .text(format!("of {count}"))
                        .vertical_alignment(VerticalAlignment::Center),
                ))
        };
        Grid::new()
            .columns([
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .children((
                button("Previous reading", "\u{e76b}", selected.saturating_sub(1)),
                Border::new().grid_column(1).content(selector),
                Border::new().grid_column(2).content(button(
                    "Next reading",
                    "\u{e76c}",
                    selected + 1,
                )),
                Border::new()
                    .grid_column(3)
                    .content(button("Jump to peak", "\u{e9d2}", self.peak)),
            ))
    }
}

impl Selection {
    pub(super) fn reading_controls(&self, ctx: &ViewContext<TerminalApp>) -> View {
        match (&self.cursor, self.active_metric()) {
            (Some(cursor), Some(_)) => cursor.view(self, ctx),
            _ => View::empty(),
        }
    }

    pub(super) fn select_reading(&mut self, index: usize) -> bool {
        let Some(metric) = self.active_metric() else {
            return false;
        };
        let Some(cursor) = &mut self.cursor else {
            return false;
        };
        let Some(row) = cursor.rows.get(index) else {
            return false;
        };
        if !(1..=self.starts.len()).contains(&row.line) || index == cursor.selected {
            return false;
        }
        cursor.selected = index;
        cursor.feedback = None;
        if let Some(peers) = &mut cursor.peers {
            peers.reset();
        }
        if let Some(tasks) = &mut cursor.tasks {
            tasks.take();
        }
        self.focus = Focus::Stdout(row.line);
        self.mark_reading(Some(metric));
        true
    }
}

#[derive(Clone)]
enum Command {
    TogglePin,
    Copy,
    Resources(ListAction),
    ShowTasks(bool),
    InspectTask(usize),
}

/// Each chart has its own immutable list of observed positions. A delayed
/// click must still belong to that chart, its selection and its baseline.
#[derive(Clone)]
pub struct ReadingAction {
    rows: Weak<[Position]>,
    selected: usize,
    pinned: Option<usize>,
    command: Command,
}

impl Cursor {
    fn request(&self, command: Command) -> ReadingAction {
        ReadingAction {
            rows: Arc::downgrade(&self.rows),
            selected: self.selected,
            pinned: self.pinned,
            command,
        }
    }

    fn accepts(&self, request: &ReadingAction) -> bool {
        (self.rows.len() > 1
            || matches!(
                request.command,
                Command::Resources(_) | Command::ShowTasks(_) | Command::InspectTask(_)
            ))
            && request.rows.ptr_eq(&Arc::downgrade(&self.rows))
            && request.selected == self.selected
            && request.pinned == self.pinned
    }

    fn comparison<'a>(
        &self,
        report: &'a TriageReport,
        sample: usize,
    ) -> Option<ColumnComparison<'a>> {
        let positions = [self.pinned?, self.selected].map(|i| {
            let row = &self.rows[i];
            (row.interval, row.line)
        });
        ColumnComparison::within_report(report, sample, positions)
    }
}

impl Panel {
    pub(in crate::app::triage) fn apply_reading_action(&mut self, request: ReadingAction) {
        let Some((report, sample, _)) = self.report_selection() else {
            return;
        };
        let report = report.clone();
        let Some(source) = self.source.as_mut().filter(|s| s.active_metric().is_some()) else {
            return;
        };
        let Some(cursor) = source.cursor.as_mut().filter(|c| c.accepts(&request)) else {
            return;
        };
        if let Command::ShowTasks(show) = request.command {
            if report.collection.samples[sample].id == "mpstat" && show != cursor.tasks.is_some() {
                cursor.tasks = show.then(matching::Tasks::new);
            }
        } else if let Command::InspectTask(line) = request.command {
            self.inspect_task(&report, sample, line);
        } else if let Command::Resources(action) = request.command {
            let Some(mut next) =
                cursor.resource_action(action, &report.collection.samples[sample].id)
            else {
                return;
            };
            // Changing cores at this interval still shows the host-wide list.
            next.tasks = cursor.tasks.as_ref().map(|_| matching::Tasks::new());
            let metric = source.active_metric();
            let peak_list = source.peak_list.clone();
            self.select_sample(sample, Some(Focus::Stdout(next.line())));
            if let Some(selection) = &mut self.source {
                selection.mark_reading(metric);
                selection.peak_list = peak_list;
                selection.cursor = Some(Box::new(next));
            }
        } else if matches!(request.command, Command::Copy) {
            let Some(text) = cursor
                .comparison(&report, sample)
                .and_then(|t| t.copy_text())
            else {
                return;
            };
            cursor.feedback = Some(match w11term::clipboard::write(&text) {
                Ok(()) => "Copied column comparison",
                Err(_) => "Could not copy column comparison. Try again.",
            });
        } else {
            cursor.pinned = cursor.pinned.is_none().then_some(cursor.selected);
            cursor.feedback = None;
            if let Some(peers) = &mut cursor.peers {
                peers.reset();
            }
        }
    }
}

impl Selection {
    pub(super) fn pin_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(cursor) = self.cursor.as_ref().filter(|c| c.rows.len() > 1) else {
            return View::empty();
        };
        if self.active_metric().is_none() {
            return View::empty();
        }
        let (title, glyph) = if cursor.pinned.is_some() {
            ("Clear pinned interval", "\u{e77a}")
        } else {
            ("Pin interval as baseline", "\u{e718}")
        };
        let request = cursor.request(Command::TogglePin);
        title_tools::button(title)
            .on_click(ctx.callback(move |_| message(Action::ReadingAction(request.clone()))))
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(title))
    }

    pub(super) fn pinned_lines(&self) -> Option<VisibleLines> {
        self.active_metric()?;
        let cursor = self.cursor.as_ref()?;
        let pinned = cursor.pinned?;
        if pinned == cursor.selected || self.focus != Focus::Stdout(cursor.line()) {
            return None;
        }
        Some(VisibleLines {
            pinned: Some(pinned),
            ..self.visible_lines()?
        })
    }

    fn pair(&self, sample: usize) -> Option<PinnedPair> {
        self.pinned_lines()?;
        let cursor = self.cursor.as_ref()?;
        Some(PinnedPair {
            sample,
            anchor: cursor
                .finding()
                .unwrap_or(Focus::Stdout(cursor.rows[cursor.peak].line)),
            baseline: cursor.rows[cursor.pinned?],
            current: cursor.rows[cursor.selected],
        })
    }

    pub(super) fn quote_pinned(
        &self,
        report: &TriageReport,
        index: usize,
        target: &VisibleLines,
    ) -> Option<Excerpt> {
        if !target.matches(&self.pinned_lines()?) {
            return None;
        }
        let cursor = self.cursor.as_ref()?;
        let sample = report.collection.samples.get(index)?;
        let table = cursor.comparison(report, index)?.into_measurements()?;
        let values = table.copy_text()?.replace("\r\n", "\n");
        let mut text = format!(
            "Linux performance sample · {} · {}\n\
             Compare two readings of the same series in one capture. Change is Current minus Pinned. \
             The baseline may be later in time. Only paired numeric measurements are included.\n\n{values}\n",
            sample.id,
            status_label(sample.status),
        );
        text.push_str(&excerpt_heading(&sample.id, "stdout", None));
        for (side, i) in [cursor.pinned?, cursor.selected].into_iter().enumerate() {
            let row = &cursor.rows[i];
            let fields = table
                .fields
                .iter()
                .filter_map(|field| Some((field.name, field.values[side]?)))
                .collect::<Vec<_>>();
            let summary = reading::interval_summary(row.interval, self.active_metric()?, &fields)
                .unwrap_or_else(|| format!("Interval {}", row.interval));
            text.push_str(&format!(
                "{}: {} · {summary}\n",
                row.line,
                table.labels()[side]
            ));
        }
        Some(Excerpt {
            text,
            table: Some(TablePosition::Pair(self.pair(index)?)),
        })
    }

    pub(super) fn pinned_table(
        &self,
        app: &TerminalApp,
        report: &TriageReport,
        sample: usize,
        width: f64,
        review: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let metric = self.active_metric()?;
        let cursor = self.cursor.as_ref()?;
        let pinned = cursor.pinned?;
        if pinned == cursor.selected {
            return Some(detail(
                "pinned-note",
                format!(
                    "Pinned interval {} · Choose another reading to compare.",
                    cursor.interval()
                ),
            ));
        }
        let table = cursor.comparison(report, sample)?;
        let review = review.filter(|_| table.has_measurements());
        let target = cursor.request(Command::Copy);
        Some(KeyedView::new(
            "pinned-table",
            compare::column_table::table_view(
                &table,
                [Some(metric); 2],
                width,
                cursor.feedback,
                review,
                compare::column_table::copy_button(
                    true,
                    move || Action::ReadingAction(target.clone()),
                    ctx,
                ),
                app.triage_journal_pair(&table, ctx),
            ),
        ))
    }
}

#[cfg(test)]
impl TablePosition {
    pub(in crate::app) fn for_test(line: usize) -> Self {
        Self::Pair(PinnedPair {
            sample: 2,
            anchor: Focus::Finding { index: 0, line: 5 },
            baseline: Position {
                interval: 3,
                line: 5,
            },
            current: Position {
                interval: line - 2,
                line,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::triage_comparison::{MetricInterval, MetricIntervals};

    fn cursor(count: usize, selected: usize) -> Option<Box<Cursor>> {
        let series = Intervals::Metric(MetricIntervals {
            metric: TriageMetric::DeviceBusy,
            subject: Some("sda".into()),
            unit: "%",
            reported: count * 2,
            complete: true,
            mean: None,
            observations: (0..count)
                .map(|i| MetricInterval {
                    interval: 2 * i + 1,
                    value: if i == 0 { 0.0 } else { 80.0 },
                    stdout_line: 3 * i + 2,
                    text: "",
                    peak: i + 1 == count,
                })
                .collect(),
        });
        Cursor::new(
            Focus::Finding {
                index: 0,
                line: count * 3 - 1,
            },
            &series,
            selected,
            "iostat",
        )
        .map(Box::new)
    }

    #[test]
    fn only_observed_intervals_are_selectable_and_long_reports_skip_the_label_list() {
        assert!(cursor(2, 2).is_none());
        let short = cursor(2, 1).unwrap();
        assert_eq!(
            short.labels.unwrap(),
            ["Interval 1 · 0.0%", "Interval 3 · 80.0%"]
        );
        let long = cursor(301, 601).unwrap();
        assert!(long.labels.is_none());
        assert_eq!((long.selected, long.peak, long.line()), (300, 300, 902));
    }

    #[test]
    fn pinned_readings_belong_to_one_cursor_selection_and_baseline() {
        let mut active = cursor(3, 1).unwrap();
        let request = active.request(Command::TogglePin);
        assert!(active.accepts(&request));
        assert!(!cursor(3, 1).unwrap().accepts(&request));
        active.pinned = Some(0);
        assert!(!active.accepts(&request));
        active.selected = 1;
        let copy = active.request(Command::Copy);
        assert!(active.accepts(&copy));
        active.selected = 2;
        assert!(!active.accepts(&copy));
        active.selected = 1;
        active.pinned = None;
        assert!(!active.accepts(&copy));
    }

    #[test]
    fn pinned_analysis_cannot_change_scope_after_navigation_or_repinning() {
        let open = || {
            let mut source = Selection::new(
                "header\nsda 0\nsdb 75\nheader\nsda 80\nsdb 9\nheader\nsda 50",
                Focus::Stdout(5),
            )
            .unwrap();
            source.cursor = cursor(3, 3);
            source.mark_reading(Some(TriageMetric::DeviceBusy));
            source.cursor.as_mut().unwrap().pinned = Some(0);
            source
        };
        let mut selection = open();
        let pair = selection.pinned_lines().unwrap();
        assert!(pair.matches(&selection.pinned_lines().unwrap()));
        assert!(!pair.matches(&open().pinned_lines().unwrap()));
        assert!(!pair.matches(&selection.visible_lines().unwrap()));
        assert!(selection.quote(&pair, "wrong stream").is_none());
        assert!(selection.apply(&selection.step(true)));
        assert!(selection.pinned_lines().is_none());
        assert!(selection.apply(&selection.step(false)));
        selection.cursor.as_mut().unwrap().pinned = Some(2);
        assert!(!pair.matches(&selection.pinned_lines().unwrap()));
        selection.cursor.as_mut().unwrap().pinned = Some(1);
        assert!(selection.pinned_lines().is_none());
        selection.cursor.as_mut().unwrap().pinned = None;
        assert!(selection.pinned_lines().is_none());
    }

    #[test]
    fn reading_steps_preserve_the_guide_and_reject_stale_or_unrelated_rows() {
        let open = || {
            let mut source =
                Selection::new("header\nsda 0\nsdb 75\nheader\nsda 80", Focus::Stdout(2)).unwrap();
            source.cursor = cursor(2, 1);
            source.mark_reading(Some(TriageMetric::DeviceBusy));
            source
        };
        let mut source = open();
        let jump = |source: &Selection, index| Step {
            owner: Arc::downgrade(&source.starts),
            from: source.focus,
            destination: Destination::Reading(index),
        };
        let next = jump(&source, 1);
        assert!(!open().apply(&next));
        assert!(!source.apply(&jump(&source, 2)));
        assert!(source.apply(&next));
        assert_eq!(source.focus, Focus::Stdout(5));
        assert_eq!(source.cursor.as_ref().unwrap().interval(), 3);
        assert!(matches!(
            source.active_metric(),
            Some(TriageMetric::DeviceBusy)
        ));
        assert!(!source.apply(&next));
        let previous = jump(&source, 0);
        assert!(source.apply(&source.step(false)));
        assert!(!source.apply(&previous));
        assert!(!source.apply(&jump(&source, 0)));
        assert!(source.apply(&source.step(true)));
        assert!(source.apply(&previous));
        assert_eq!(source.focus, Focus::Stdout(2));
        assert!(matches!(
            source.active_metric(),
            Some(TriageMetric::DeviceBusy)
        ));
    }
}
