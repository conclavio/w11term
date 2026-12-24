//! Local inspection of one numbered report row. Journal lookups require a separate click.
use super::*;
use std::borrow::Cow;
use w11term::ssh::TriageMetric;

mod reading_cursor;
mod resources;
use reading_cursor::Cursor;
pub use reading_cursor::ReadingAction;
pub(in crate::app) use reading_cursor::TablePosition;
pub use resources::ListAction;

pub(in crate::app) struct Excerpt {
    pub text: String,
    pub table: Option<TablePosition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Focus {
    // Multiple findings can peak on the same physical line.
    Finding { index: usize, line: usize },
    Stdout(usize),
    Stderr(usize),
}

impl Focus {
    pub(in crate::app) fn label(self) -> String {
        match self {
            Self::Finding { line: n, .. } | Self::Stdout(n) => format!("stdout line {n}"),
            Self::Stderr(n) => format!("stderr line {n}"),
        }
    }

    fn number(self) -> usize {
        match self {
            Self::Stdout(n) | Self::Finding { line: n, .. } | Self::Stderr(n) => n,
        }
    }

    fn data(self, report: &TriageReport, index: usize) -> Option<&str> {
        let sample = report.collection.samples.get(index)?;
        Some(if matches!(self, Self::Stderr(_)) {
            &sample.stderr.text
        } else {
            &sample.stdout.text
        })
    }

    pub(in crate::app) fn exists(self, report: &TriageReport, index: usize) -> bool {
        let n = self.number();
        self.data(report, index)
            .is_some_and(|text| n > 0 && n <= text.len() && text.lines().nth(n - 1).is_some())
    }
}

// Build offsets only for the selected stream. The index also ties a queued
// click to this particular opening of the report, check and stream.
pub(super) struct Selection {
    pub(super) focus: Focus,
    pub(super) search: Option<Box<find::Search>>,
    reading: Option<(Focus, TriageMetric)>,
    timeline: Option<Arc<FindingTimeline>>,
    peak_list: resources::ListState,
    cursor: Option<Box<Cursor>>,
    cpu_origin: Option<Box<(usize, Selection)>>,
    starts: Arc<[usize]>,
}

#[derive(Clone)]
pub(crate) struct VisibleLines {
    owner: Weak<[usize]>,
    focus: Focus,
    // Present only for the explicit comparison action, never for nearby lines.
    pinned: Option<usize>,
    ranking: Option<resources::Ranking>,
}

impl VisibleLines {
    fn matches(&self, current: &Self) -> bool {
        self.focus == current.focus
            && self.pinned == current.pinned
            && self.owner.ptr_eq(&current.owner)
            && match (&self.ranking, &current.ranking) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
    }
}

#[derive(Clone)]
pub struct Step {
    owner: Weak<[usize]>,
    from: Focus,
    destination: Destination,
}

#[derive(Clone, Copy)]
enum Destination {
    Line { next: bool },
    Reading(usize),
}

impl Selection {
    pub(super) fn for_report(report: &TriageReport, sample: usize, focus: Focus) -> Option<Self> {
        Self::new(focus.data(report, sample)?, focus)
    }

    pub(super) fn visit(&self) -> Weak<[usize]> {
        Arc::downgrade(&self.starts)
    }

    fn new(text: &str, focus: Focus) -> Option<Self> {
        let mut offset = 0;
        let starts: Arc<[usize]> = text
            .split_inclusive('\n')
            .map(|line| {
                let start = offset;
                offset += line.len();
                start
            })
            .collect();
        (1..=starts.len())
            .contains(&focus.number())
            .then_some(Self {
                focus,
                starts,
                search: None,
                reading: None,
                timeline: None,
                peak_list: resources::ListState::default(),
                cursor: None,
                cpu_origin: None,
            })
    }

    // Highlight the fields that produced the original comparison only on
    // its own line. Neighbors can be different CPUs or entirely new tables.
    pub(super) fn mark_reading(&mut self, metric: Option<TriageMetric>) {
        self.reading = metric.map(|m| (self.focus, m));
    }

    fn active_metric(&self) -> Option<TriageMetric> {
        let (focus, metric) = self.reading?;
        (focus == self.focus).then_some(metric)
    }

    pub(super) fn finding_views(
        &self,
        probe: &str,
        ctx: &ViewContext<TerminalApp>,
        review: Option<View>,
        fields: &mut Vec<KeyedView>,
    ) {
        let Some(timeline) = &self.timeline else {
            return;
        };
        let Some(series) = timeline.series() else {
            return;
        };
        let owner = Arc::downgrade(timeline);
        let inspect = ctx.callback(move |interval: Option<usize>| {
            interval.map_or(Message::ControlIdle, |n| {
                message(Action::InspectFindingInterval(owner.clone(), n))
            })
        });
        if series.reported() > 1
            && let Some(chart) = compare::interval_chart::finding(&series, probe, &inspect)
        {
            fields.push(chart);
        }
        if let w11term::triage_comparison::Intervals::Metric(metric) = &series
            && let Some(list) =
                resources::view(timeline, probe, metric, &self.peak_list, review, ctx)
        {
            fields.push(list);
        }
    }

    fn rows<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (usize, Cow<'a, str>)> + 'a {
        let number = self.focus.number();
        let start = number.saturating_sub(3);
        let hit = self.search.as_ref().and_then(|search| search.hit());
        text[self.starts[start]..]
            .lines()
            .take(number + 2 - start)
            .enumerate()
            .map(move |(i, row)| {
                let i = start + i;
                let offset = hit
                    .filter(|h| h.line() == i + 1)
                    .and_then(|h| h.offset().checked_sub(self.starts[i]));
                (i + 1, preview(row, offset))
            })
    }

    fn reveal(&self, pages: &mut [pages::Pages; 2]) {
        let stream = usize::from(matches!(self.focus, Focus::Stderr(_)));
        pages[stream].reveal(self.starts[self.focus.number() - 1]);
    }

    fn numbered<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (usize, String, bool)> + 'a {
        self.rows(text).map(|(line, preview)| {
            let shortened = matches!(preview, Cow::Owned(_));
            let row = display_output(&preview).replace('\r', "\\r");
            (line, format!("{line}: {row}"), shortened)
        })
    }

    fn visible_lines(&self) -> Option<VisibleLines> {
        // The numbered source view can come from search, a citation, or
        // opening a saved report at a line. Findings use the sample view.
        if matches!(self.focus, Focus::Finding { .. }) {
            return None;
        }
        Some(VisibleLines {
            owner: Arc::downgrade(&self.starts),
            focus: self.focus,
            pinned: None,
            ranking: None,
        })
    }

    fn quote(&self, target: &VisibleLines, text: &str) -> Option<String> {
        if !target.matches(&self.visible_lines()?) {
            return None;
        }
        let mut rows = String::new();
        for (_, label, _) in self.numbered(text) {
            rows.push_str(&label);
            rows.push('\n');
        }
        Some(rows)
    }

    fn step(&self, next: bool) -> Step {
        Step {
            owner: Arc::downgrade(&self.starts),
            from: self.focus,
            destination: Destination::Line { next },
        }
    }

    pub(super) fn apply(&mut self, step: &Step) -> bool {
        if self.focus != step.from || !step.owner.ptr_eq(&Arc::downgrade(&self.starts)) {
            return false;
        }
        let next = match step.destination {
            Destination::Line { next } => next,
            Destination::Reading(index) => return self.select_reading(index),
        };
        let n = self.focus.number();
        let to = if next { n + 1 } else { n - 1 };
        if !(1..=self.starts.len()).contains(&to) {
            return false;
        }
        self.focus = match self.focus {
            Focus::Stderr(_) => Focus::Stderr(to),
            Focus::Stdout(_) => Focus::Stdout(to),
            Focus::Finding { .. } => return false,
        };
        true
    }
}

impl Panel {
    pub(in crate::app) fn visible_lines(&self) -> Option<VisibleLines> {
        self.report_selection()?;
        self.source.as_ref()?.visible_lines()
    }

    pub(in crate::app) fn pinned_lines(&self) -> Option<VisibleLines> {
        self.report_selection()?;
        self.source.as_ref()?.pinned_lines()
    }

    pub(in crate::app) fn ranking_lines(&self) -> Option<VisibleLines> {
        self.report_selection()?;
        if self.search.is_some() {
            return None;
        }
        let source = self.source.as_ref()?;
        let (list, _, _) = source.resource_table()?;
        Some(VisibleLines {
            owner: Arc::downgrade(&source.starts),
            focus: source.focus,
            pinned: None,
            ranking: Some(list.ranking()),
        })
    }

    pub(in crate::app) fn quote_visible_lines(&mut self, target: &VisibleLines) -> Option<Excerpt> {
        let (report, index, _) = self.report_selection()?;
        let selection = self.source.as_ref()?;
        if let Some(ranking) = &target.ranking {
            if !target.matches(&self.ranking_lines()?) {
                return None;
            }
            let (list, timeline, table) = selection.resource_table()?;
            let order = list.displayed(ranking)?;
            let Some(text) = timeline.resource_review(table, order) else {
                self.source.as_mut()?.ranking_too_large();
                return None;
            };
            let table = TablePosition::Ranking(Arc::new(selection.ranking_position(index)?));
            return Some(Excerpt {
                text,
                table: Some(table),
            });
        }
        if target.pinned.is_some() {
            return selection.quote_pinned(report, index, target);
        }
        let sample = report.collection.samples.get(index)?;
        let (stream, output) = match target.focus {
            Focus::Stdout(_) => ("stdout", &sample.stdout),
            Focus::Stderr(_) => ("stderr", &sample.stderr),
            Focus::Finding { .. } => return None,
        };
        let rows = selection.quote(target, &output.text)?;
        let mut context = String::new();
        if let Focus::Stdout(line) = target.focus
            && let Some(cursor) = &selection.cursor
            && let Some(metric) = selection.active_metric()
            && selection
                .rows(&output.text)
                .any(|(n, row)| n == line && matches!(row, Cow::Borrowed(_)))
            && let Some(fields) = sample.reading_columns(line)
            && let Some(summary) = reading::interval_summary(cursor.interval(), metric, &fields)
        {
            context = summary;
            context.push('\n');
        }
        let warning = if output.at_byte_limit {
            "[Capture byte limit reached]\n"
        } else {
            ""
        };
        Some(Excerpt {
            table: None,
            text: format!(
                "Linux performance sample · {} · {}\nVisible rows around {} · An ellipsis can indicate omitted text\n{context}{}{warning}{rows}",
                sample.id,
                status_label(sample.status),
                target.focus.label(),
                excerpt_heading(&sample.id, stream, sample.fallback_source())
            ),
        })
    }

    pub(super) fn focus_line(&mut self, focus: Option<Focus>) {
        self.source = focus.and_then(|focus| {
            let Content::Report { report, .. } = self.content.as_ref()? else {
                return None;
            };
            let mut source = Selection::for_report(report, self.sample, focus)?;
            if let Focus::Finding { index, .. } = focus {
                source.timeline = FindingTimeline::new(report, self.sample, index).map(Arc::new);
            }
            source.reveal(&mut self.output_pages);
            Some(source)
        });
    }

    pub(super) fn inspect_process(&mut self, pid: NonZeroU32, owner: &Weak<TriageReport>) {
        let Some((report, _, None | Some(Focus::Finding { .. }))) = self.report_selection() else {
            return;
        };
        if self.resource != TriageResource::Cpu
            || self.trace.pending.is_some()
            || !owner.ptr_eq(&Arc::downgrade(report))
        {
            return;
        }
        let Some(process) = self.busy_processes.iter().find(|p| p.pid == pid) else {
            return;
        };
        let (probe, line) = process.evidence();
        let Some(index) = report.collection.samples.iter().position(|s| s.id == probe) else {
            return;
        };
        let history = process.history(report, index);
        let metric = process.cpu_metric();
        self.select_sample(index, Some(Focus::Stdout(line)));
        if let Some(selection) = &mut self.source {
            selection.mark_reading(metric);
            selection.cursor = history.map(|h| Box::new(Cursor::process(h)));
        }
    }

    pub(super) fn inspect_finding_interval(
        &mut self,
        owner: &Weak<FindingTimeline>,
        interval: usize,
    ) {
        self.inspect_reading(owner, interval, None);
    }

    fn inspect_reading(
        &mut self,
        owner: &Weak<FindingTimeline>,
        interval: usize,
        resource_line: Option<usize>,
    ) {
        let Some((report, sample, Some(anchor @ Focus::Finding { index, .. }))) =
            self.report_selection()
        else {
            return;
        };
        let Some(source) = self.source.as_ref() else {
            return;
        };
        let Some(timeline) = source.timeline.as_ref() else {
            return;
        };
        if self.search.is_some() || !owner.ptr_eq(&Arc::downgrade(timeline)) {
            return;
        }
        let Some(cursor) = Cursor::from_timeline(
            anchor,
            timeline,
            interval,
            resource_line,
            &report.collection.samples[sample].id,
        ) else {
            return;
        };
        let peak_list = source.peak_list.clone();
        let metric = report.findings[index].metric();
        self.select_sample(sample, Some(Focus::Stdout(cursor.line())));
        if let Some(selection) = &mut self.source {
            selection.mark_reading(metric);
            selection.peak_list = peak_list;
            selection.cursor = Some(Box::new(cursor));
        }
    }

    pub(super) fn restore_finding(&mut self) -> bool {
        let Some(anchor) = self
            .source
            .as_ref()
            .and_then(|s| s.cursor.as_ref())
            .and_then(|c| c.finding())
        else {
            return false;
        };
        let peak_list = self
            .source
            .as_ref()
            .map(|s| s.peak_list.clone())
            .unwrap_or_default();
        self.select_sample(self.sample, Some(anchor));
        if let Some(source) = &mut self.source {
            source.peak_list = peak_list;
        }
        true
    }

    pub(super) fn step_source(&mut self, step: &Step) {
        if self.report_selection().is_some()
            && let Some(source) = &mut self.source
            && source.apply(step)
        {
            source.reveal(&mut self.output_pages);
        }
    }

    pub(in crate::app) fn inspect_source(&mut self, sample: usize, focus: Focus) {
        if let Some((report, ..)) = self.report_selection()
            && focus.exists(report, sample)
        {
            self.select_sample(sample, Some(focus));
        }
    }
}

// A match can start just before the usual cut. Leave room for the entire
// literal (at most QUERY_BYTES Unicode characters), even after case folding.
fn preview(row: &str, offset: Option<usize>) -> Cow<'_, str> {
    let Some(prefix) = offset.and_then(|at| row.get(..at)) else {
        return log_text::preview(row.into(), None);
    };
    let Some((end, _)) = row.char_indices().nth(log_text::DISPLAY_COLUMNS) else {
        return row.into();
    };
    let start = prefix
        .char_indices()
        .rev()
        .nth(log_text::DISPLAY_COLUMNS - w11term::triage_search::QUERY_BYTES - 1)
        .map_or(0, |(index, _)| index);
    if start == 0 {
        return format!("{}…", &row[..end]).into();
    }
    let suffix = &row[start..];
    format!("…{}", log_text::preview(suffix.into(), None)).into()
}

pub(super) struct Presentation<'a> {
    pub comparison_side: Option<&'a str>,
    pub app: &'a TerminalApp,
    pub panel_width: f64,
    pub local_timestamps: bool,
}

pub(super) fn view(
    report: &TriageReport,
    index: usize,
    selection: &Selection,
    actions: SampleActions,
    presentation: Presentation<'_>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Presentation {
        comparison_side,
        app,
        panel_width,
        local_timestamps,
    } = presentation;
    let sample = &report.collection.samples[index];
    let probe = &report.target.probes[index];
    let focus = selection.focus;
    let text = focus.data(report, index).unwrap();
    let number = focus.number();
    let button = |name: &'static str, glyph: &'static str, next: bool| {
        let step = selection.step(next);
        title_tools::button(name)
            .is_enabled(if next {
                number < selection.starts.len()
            } else {
                number > 1
            })
            .on_click(ctx.callback(move |_| message(Action::StepSource(step.clone()))))
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    };
    let back = ctx.callback(|_| message(Action::BackToSample));
    let mut title = format!("{} · {}", sample.id, focus.label());
    if let Some(side) = comparison_side {
        title = format!("{side} · {title}");
    } else if let Some(cursor) = &selection.cursor
        && selection.active_metric().is_some()
    {
        title = format!("Interval {} · {title}", cursor.interval());
    }
    if !matches!(focus, Focus::Stderr(_))
        && let Some(source) = sample.fallback_source()
    {
        title.push_str(&format!(" · {source} fallback"));
    }
    let back_label = if comparison_side.is_some() {
        "Back to triage comparison"
    } else if selection.cpu_origin.is_some() {
        "Back to CPU reading"
    } else if selection
        .cursor
        .as_ref()
        .and_then(|c| c.finding())
        .is_some()
    {
        "Back to triage finding"
    } else if selection.search.is_some() {
        "Back to triage search"
    } else {
        "Back to triage report"
    };
    let mut shortened = false;
    let mut reading = None;
    let mut local_clock = None;
    let mut timed_row = None;
    let rows: Vec<_> = selection
        .numbered(text)
        .map(|(line, label, clipped)| {
            let active = line == number;
            shortened |= clipped;
            if active && !clipped && matches!(focus, Focus::Stdout(_)) {
                // Resolve only the selected observation. Keep the numbered
                // evidence and the text used by search and Analysis unchanged.
                let fields = sample.reading_columns(line);
                if fields.is_some() || matches!(sample.id.as_str(), "dmesg" | "top" | "uptime") {
                    let raw = text[selection.starts[line - 1]..]
                        .lines()
                        .next()
                        .unwrap_or_default();
                    local_clock = w11term::triage_comparison::local_observation_time(sample, raw);
                    timed_row = Some(raw);
                }
                if let Some(fields) = fields {
                    reading = Some(reading::table(
                        "source-reading",
                        sample,
                        &fields,
                        local_clock.as_deref().filter(|_| local_timestamps),
                        selection.active_metric(),
                        &reading::Layout::single(panel_width),
                    ));
                }
            }
            let content = TextBlock::new()
                .text(label)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true);
            let frame = Border::new().padding(Thickness::uniform(8.0));
            KeyedView::new(
                line,
                if active {
                    frame
                        .background(Color::rgb(36, 66, 89))
                        .content(content.font_weight(FontWeight::SEMI_BOLD))
                } else {
                    frame.content(content)
                },
            )
        })
        .collect();
    let notice = if shortened {
        "Original local output · May include redacted values\nLong rows shortened · Return to the report for full output"
    } else {
        "Original local output · May include redacted values"
    };
    let stamp = local_clock.as_deref().filter(|_| local_timestamps);
    let notice = TextBlock::new()
        .text(notice)
        .vertical_alignment(VerticalAlignment::Center)
        .text_wrapping(TextWrapping::Wrap);
    let notice = if local_clock.is_some() {
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                notice,
                Border::new()
                    .grid_column(1)
                    .content(local_time_toggle(local_timestamps, ctx)),
            ))
    } else {
        Border::new().content(notice)
    };
    if reading.is_none()
        && let Some(time) = stamp
    {
        reading = Some(detail("source-clock", format!("Local time · {time}")));
    }
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .margin(12.0)
                .content(diagnostics::header_with_action(
                    "Triage source",
                    "Close performance triage",
                    ctx.callback(|_| message(Action::Close)),
                    None,
                    Some((back_label, back)),
                    ctx,
                )),
            Border::new().grid_row(1).padding(12.0).content(
                ScrollViewer::new().content(
                    StackPanel::new().spacing(8.0).children((
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                            .children((
                                TextBlock::new()
                                    .text(title)
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_wrapping(TextWrapping::Wrap),
                                actions.sample,
                                StackPanel::new()
                                    .grid_column(2)
                                    .orientation(Orientation::Horizontal)
                                    .children((
                                        app.triage_journals(timed_row, ctx),
                                        selection.pin_button(ctx),
                                        button("Previous source line", "\u{e70e}", false),
                                        button("Next source line", "\u{e70d}", true),
                                    )),
                            )),
                        selection.reading_controls(ctx),
                        TextBlock::new()
                            .text(display_output(&probe.command))
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                        notice,
                        StackPanel::new().spacing(2.0).keyed_children(
                            reading
                                .into_iter()
                                .chain(selection.other_resources(actions.ranking, ctx))
                                .chain(selection.matching_processes(report, index, stamp, ctx))
                                .chain(selection.pinned_table(
                                    app,
                                    report,
                                    index,
                                    panel_width,
                                    actions.pinned,
                                    ctx,
                                ))
                                .chain(rows)
                                .collect::<Vec<_>>(),
                        ),
                    )),
                ),
            ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_comparison_guide_follows_only_the_original_line() {
        let mut selection = Selection::new("old\npeak\nnew", Focus::Stdout(2)).unwrap();
        assert!(selection.active_metric().is_none());
        selection.mark_reading(Some(TriageMetric::CpuBusy));
        assert!(selection.apply(&selection.step(true)));
        assert!(selection.active_metric().is_none());
        assert!(selection.apply(&selection.step(false)));
        assert!(matches!(
            selection.active_metric(),
            Some(TriageMetric::CpuBusy)
        ));
    }

    #[test]
    fn preview_keeps_even_a_match_crossing_the_cut_in_view() {
        for count in [0, 2047, 2048, 50_000] {
            let prefix = "界".repeat(count);
            let row = format!("{prefix}aβc{}", "雪".repeat(5000));
            let part = preview(&row, Some(prefix.len()));
            assert!(part.contains("aβc") && part.chars().count() <= log_text::DISPLAY_COLUMNS + 2);
        }
        assert_eq!(preview("short", Some(3)), "short");
    }

    #[test]
    fn quote_freezes_visible_lines_and_rejects_other_positions_and_reopened_sources() {
        let text = format!(
            "outside\r\none\r\n\n界\r\u{1b}\u{202e}\nfour\n{}\nsecret\n",
            "α".repeat(5000)
        );
        let mut source = Selection::new(&text, Focus::Stderr(4)).unwrap();
        assert!(
            Selection::new(&text, Focus::Finding { index: 0, line: 4 })
                .unwrap()
                .visible_lines()
                .is_none()
        );
        let target = source.visible_lines().unwrap();
        let quote = source.quote(&target, &text).unwrap();
        assert!(quote.starts_with("2: one\n3: \n4: 界\\r\\u{1b}\\u{202e}\n5: four\n6: α"));
        assert!(quote.ends_with("…\n") && quote.lines().count() == 5);
        assert!(!quote.contains("outside") && !quote.contains("secret"));
        assert!(source.apply(&source.step(true)));
        assert!(source.quote(&target, &text).is_none());
        let mut reopened = Selection::new(&text, Focus::Stderr(4)).unwrap();
        reopened.search = Some(Box::default());
        assert!(reopened.quote(&target, &text).is_none());
    }

    #[test]
    fn stepping_follows_physical_lines_in_one_stream_and_rejects_stale_clicks() {
        let text = "α\r\n\nβ\n";
        let mut selection = Selection::new(text, Focus::Stderr(1)).unwrap();
        assert_eq!(&*selection.starts, &[0, 4, 5]);
        assert!(Selection::new("", Focus::Stdout(1)).is_none());
        assert!(Selection::new(text, Focus::Stderr(0)).is_none());
        assert!(Selection::new(text, Focus::Stderr(4)).is_none());
        assert!(!selection.apply(&selection.step(false)));
        let next = selection.step(true);
        let mut reopened = Selection::new(text, Focus::Stderr(1)).unwrap();
        assert!(!reopened.apply(&next));
        assert!(selection.apply(&next));
        assert!(!selection.apply(&next));
        assert_eq!(selection.focus, Focus::Stderr(2));
        assert!(selection.apply(&selection.step(true)));
        assert_eq!(selection.focus, Focus::Stderr(3));
        assert!(!selection.apply(&selection.step(true)));
        assert!(selection.apply(&selection.step(false)));
        assert_eq!(selection.focus, Focus::Stderr(2));
    }

    #[test]
    fn crossing_a_page_boundary_keeps_back_on_the_selected_line() {
        let text = "line\n".repeat(150) + "last";
        let mut selected = Selection::new(&text, Focus::Stdout(150)).unwrap();
        let mut pages = [pages::Pages::new(&text), pages::Pages::new(&text)];
        assert!(selected.apply(&selected.step(true)));
        selected.reveal(&mut pages);
        assert_eq!(pages[0].render(&text, str::to_owned), "last");
        assert!(pages[1].render(&text, str::to_owned).starts_with("line"));
        assert!(selected.apply(&selected.step(false)));
        selected.reveal(&mut pages);
        assert!(pages[0].render(&text, str::to_owned).starts_with("line"));
    }
}
