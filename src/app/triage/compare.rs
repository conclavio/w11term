use super::*;
use crate::app::openrouter_assistance::{
    clip,
    triage_changes::{Selection, Source},
};
use std::fmt::Write as _;
use w11term::ssh::TriageMetric;
#[cfg(test)]
use w11term::triage_comparison::ProcessIntervals;
use w11term::triage_comparison::{
    BundlePosition, Change, Filter, Intervals, SIDES, check_complete, check_status,
    compact_local_window, coverage_summary,
};

pub(super) mod budget;
pub(super) mod column_table;
pub use column_table::ColumnTarget;
pub(super) mod interval_chart;
mod list_page;
mod review_intervals;

const NOT_OBSERVED: &str = "Process not observed";
pub(super) const MAX_INLINE_INTERVALS: usize = 256;
const OUTSIDE_INTERVALS: &str = "Outside reported intervals";

fn interval_title(metric: TriageMetric) -> &'static str {
    match metric {
        TriageMetric::ProcessCpu => "Process CPU by interval",
        TriageMetric::CpuBusy => "CPU busy by interval",
        TriageMetric::RunnableTasks => "Runnable tasks by interval",
        TriageMetric::BlockedTasks => "Blocked tasks by interval",
        TriageMetric::SystemIoWait => "System I/O wait by interval",
        TriageMetric::SystemSteal => "System steal time by interval",
        TriageMetric::SwapIn => "Swap in by interval",
        TriageMetric::SwapOut => "Swap out by interval",
        TriageMetric::LogicalCpuBusy => "Logical CPU busy by interval",
        TriageMetric::LogicalCpuIoWait => "I/O wait by interval",
        TriageMetric::LogicalCpuSteal => "Steal time by interval",
        TriageMetric::DeviceBusy => "Device busy time by interval",
        TriageMetric::DiskQueue => "Disk queue by interval",
        TriageMetric::IoLatency => "I/O latency by interval",
        TriageMetric::DiskRead => "Disk read rate by interval",
        TriageMetric::DiskWrite => "Disk write rate by interval",
        TriageMetric::DiskThroughput => "Disk throughput by interval",
        TriageMetric::DiskReadIops => "Read IOPS by interval",
        TriageMetric::DiskWriteIops => "Write IOPS by interval",
        TriageMetric::DiskIops => "Disk IOPS by interval",
        TriageMetric::InterfaceReceive => "Receive rate by interval",
        TriageMetric::InterfaceTransmit => "Transmit rate by interval",
        TriageMetric::InterfaceTraffic => "Interface traffic by interval",
        TriageMetric::TcpRetransmits => "TCP retransmits by interval",
        TriageMetric::TcpInputErrors => "TCP input errors by interval",
        _ => "Readings by interval",
    }
}

fn unobserved(series: &Intervals<'_>) -> &'static str {
    match series {
        Intervals::Process(_) => NOT_OBSERVED,
        Intervals::Metric(_) => "No valid reading",
    }
}

pub enum EditFilter {
    Query(String),
    ChangesOnly(bool),
}

pub struct Comparison {
    pub(super) model: Arc<TriageComparison>,
    pub(super) filter: Filter,
    visit: Arc<()>,
    filtered: Vec<usize>,
    page: list_page::Page,
    selected: Option<usize>,
    swapped: bool,
    intervals_expanded: bool,
    columns_expanded: bool,
    column_feedback: Option<(ColumnTarget, &'static str)>,
    selected_interval: Option<usize>,
    pub(super) inspection: Option<Inspection>,
    budgets: Option<budget::Review>,
    editor: Option<budget::Editor>,
}

#[derive(Clone)]
pub struct Inspect {
    page: Weak<[usize]>,
    change: usize,
    side: usize,
    focus: Focus,
    interval: Option<usize>,
}

impl Inspect {
    fn heading(
        self,
        key: String,
        label: String,
        probe: &str,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let interval = self
            .interval
            .map(|n| format!(" interval {n}"))
            .unwrap_or_default();
        let action = format!(
            "Inspect {} {probe}{interval} {}",
            SIDES[self.side],
            self.focus.label()
        );
        KeyedView::new(
            key,
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(label)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    title_tools::button(&action)
                        .grid_column(1)
                        .on_click(
                            ctx.callback(move |_| message(Action::InspectComparison(self.clone()))),
                        )
                        .content(FontIcon::new().glyph("\u{e8a5}"))
                        .tooltip_with(title_tools::below("Inspect this reading with nearby lines")),
                )),
        )
    }
}

pub(super) struct Inspection {
    pub side: usize,
    pub probe: usize,
    pub selection: source::Selection,
    interval: Option<(usize, Focus)>,
}

impl Inspection {
    pub(super) fn context(&self) -> String {
        let side = SIDES[self.side];
        if let Some((interval, focus)) = self.interval
            && self.selection.focus == focus
        {
            return format!("{side} · Interval {interval}");
        }
        side.to_owned()
    }
}

impl Panel {
    pub(in crate::app) fn selected_change(&self) -> Option<Selection> {
        if !self.open || self.pending.is_some() {
            return None;
        }
        let view = self.comparison.as_ref()?;
        if view.inspection.is_some() || view.editing_budget() {
            return None;
        }
        let index = view.selected?;
        let change = view.model.changes().get(index)?;
        let interval = view.selected_interval.filter(|&n| {
            view.intervals_expanded
                && n > 0
                && view
                    .review_pair(change)
                    .is_some_and(|[a, b]| n <= a.reported().max(b.reported()))
        });
        Some(Selection {
            scope: view.model.scope(),
            index,
            interval,
        })
    }

    pub(in crate::app) fn change_metric(&self, selection: Selection) -> Option<String> {
        if self.selected_change()? != selection {
            return None;
        }
        let view = self.comparison.as_ref()?;
        let model = &view.model;
        let change = model.changes().get(selection.index)?;
        if let Some(n) = selection.interval {
            let [before, after] = view.review_pair(change)?;
            let probe = &model.reports()[0].target.probes[change.probe].id;
            return Some(format!(
                "{} · {} · {}{}",
                review_intervals::line(probe, n, &before, &after),
                review_intervals::coverage(&before, SIDES[0]),
                review_intervals::coverage(&after, SIDES[1]),
                review_intervals::resource_note(&before, &after)
            ));
        }
        Some(model.change_measurement(change))
    }

    pub(in crate::app) fn matches_pair(&self, source: &Source) -> bool {
        self.pending.is_none()
            && self.comparison.as_ref().is_some_and(|view| {
                !view.editing_budget()
                    && if source.is_budget() {
                        view.matches_budget(source)
                    } else {
                        source.matches(&view.visit, view.swapped)
                    }
            })
    }

    pub(in crate::app) fn focus_change(
        &mut self,
        scope: Scope,
        index: usize,
        interval: Option<usize>,
        columns: bool,
    ) {
        let Some(view) = &mut self.comparison else {
            return;
        };
        view.inspection = None;
        if view.model.scope() != scope {
            view.model = Arc::new(view.model.with_scope(scope));
        }
        view.selected = Some(index);
        view.selected_interval = interval;
        view.intervals_expanded |= interval.is_some();
        view.columns_expanded |= columns;
        view.refresh_visible();
        if view.selected != Some(index) {
            view.filter = Filter::default();
            view.selected = Some(index);
            view.refresh_visible();
        }
    }
}

impl Comparison {
    pub fn new(reports: [Arc<TriageReport>; 2], paths: [Option<PathBuf>; 2]) -> Self {
        Self::restore(TriageComparison::new(reports, paths), Filter::default())
    }

    pub(super) fn restore(model: TriageComparison, filter: Filter) -> Self {
        let model = Arc::new(model);
        let filtered = model.matching_rows(&filter);
        let saved = model
            .bundle_position()
            .filter(|p| filtered.contains(&p.index));
        let selected = saved.map(|p| p.index).or_else(|| filtered.first().copied());
        Self {
            model,
            filter,
            visit: Arc::new(()),
            page: list_page::Page::containing(&filtered, selected),
            filtered,
            selected,
            swapped: false,
            intervals_expanded: saved.is_some_and(|p| p.expanded),
            columns_expanded: false,
            column_feedback: None,
            selected_interval: saved.and_then(|p| p.interval),
            inspection: None,
            budgets: None,
            editor: None,
        }
    }

    pub(super) fn bundle_position(&self) -> Option<BundlePosition> {
        Some(BundlePosition {
            index: self.selected?,
            expanded: self.intervals_expanded,
            interval: self.selected_interval,
        })
    }

    pub(super) fn inspect(&mut self, target: Inspect) {
        if !target.page.ptr_eq(&Arc::downgrade(&self.page.rows))
            || self.selected != Some(target.change)
            || self.inspection.is_some()
            || target
                .interval
                .is_some_and(|n| !self.intervals_expanded || self.selected_interval != Some(n))
        {
            return;
        }
        let change = &self.model.changes()[target.change];
        let probe = change.probe;
        let report = &self.model.reports()[target.side];
        if let Some(mut selection) = source::Selection::for_report(report, probe, target.focus) {
            selection.mark_reading(self.model.observation_metric(change, target.side));
            self.inspection = Some(Inspection {
                side: target.side,
                probe,
                selection,
                interval: target.interval.map(|n| (n, target.focus)),
            });
        }
    }

    pub fn select(&mut self, marker: &Arc<[usize]>, index: usize) {
        if let Some(row) = self.page.select(marker, index) {
            self.selected = Some(row);
        }
    }

    pub(super) fn turn_page(&mut self, marker: &Arc<[usize]>, start: usize) {
        if let Some(row) = self.page.turn(&self.filtered, marker, start) {
            self.selected = Some(row);
        }
    }

    pub(super) fn edit_filter(&mut self, visit: &Arc<()>, edit: EditFilter) {
        if !Arc::ptr_eq(&self.visit, visit) {
            return;
        }
        match edit {
            EditFilter::Query(query) if query != self.filter.query => self.filter.query = query,
            EditFilter::ChangesOnly(enabled) if enabled != self.filter.changes_only => {
                self.filter.changes_only = enabled
            }
            _ => return,
        }
        self.refresh_visible();
    }

    fn interval_metric(&self) -> Option<TriageMetric> {
        self.model
            .interval_metric(self.model.changes().get(self.selected?)?)
    }

    fn review_pair(&self, change: &Change) -> Option<[Intervals<'_>; 2]> {
        // Keep the existing process timeline. Other measurements are
        // opt-in by expanding the chart in the comparison.
        if self.model.scope() != Scope::Processes && !self.intervals_expanded {
            return None;
        }
        let [Some(a), Some(b)] = [0, 1].map(|side| self.model.intervals(change, side)) else {
            return None;
        };
        let count = a.reported().max(b.reported());
        if count > MAX_INLINE_INTERVALS
            && (!self.intervals_expanded
                || !matches!(self.selected_interval, Some(n) if (1..=count).contains(&n)))
        {
            // Opening the overview of a large import must not silently add
            // thousands of individual readings to the Analysis draft.
            return None;
        }
        Some([a, b])
    }

    pub(super) fn expand_intervals(&mut self, visit: &Arc<()>, expanded: bool) {
        if Arc::ptr_eq(&self.visit, visit) && self.interval_metric().is_some() {
            self.intervals_expanded = expanded;
        }
    }

    pub(super) fn select_interval(
        &mut self,
        page: &Arc<[usize]>,
        change: usize,
        interval: Option<usize>,
    ) {
        // Retired bars and pickers can still deliver queued events when
        // another change, filter or report order has replaced the chart.
        if Arc::ptr_eq(&self.page.rows, page)
            && self.selected == Some(change)
            && self.interval_metric().is_some()
            && self.intervals_expanded
        {
            self.selected_interval = interval;
        }
    }

    fn refresh_visible(&mut self) {
        self.filtered = self.model.matching_rows(&self.filter);
        self.selected = self
            .selected
            .filter(|row| self.filtered.contains(row))
            .or_else(|| self.filtered.first().copied());
        self.page = list_page::Page::containing(&self.filtered, self.selected);
    }

    pub(super) fn set_scope(&mut self, revision: &Arc<TriageComparison>, scope: Scope) {
        if Arc::ptr_eq(&self.model, revision) && self.model.scope() != scope {
            if !self.model.scope().includes_checks() || !scope.includes_checks() {
                self.selected = None;
                self.selected_interval = None;
                self.intervals_expanded = false;
            }
            self.model = Arc::new(self.model.with_scope(scope));
            self.refresh_visible();
        }
    }

    pub(super) fn swap(&mut self, revision: &Arc<TriageComparison>) {
        if !Arc::ptr_eq(&self.model, revision) {
            return;
        }
        let comparison = self.model.swapped();
        self.budgets = None;
        self.editor = None;
        self.selected = self
            .selected
            .and_then(|index| self.model.changes().get(index))
            .and_then(|change| {
                comparison
                    .changes()
                    .iter()
                    .position(|other| other.matches_swapped(change))
            });
        self.model = Arc::new(comparison);
        self.refresh_visible();
        self.swapped = !self.swapped;
    }

    pub(super) fn swapped_baseline(&self) -> Option<(Arc<TriageReport>, Option<PathBuf>)> {
        self.swapped.then(|| self.model.before_source())
    }

    fn source(&self, side: usize, shared_target: bool) -> View {
        let report = &self.model.reports()[side];
        let name = self.model.source_name(side);
        let mut fields = vec![detail(
            "file",
            display_output(&format!("{} · {name}", SIDES[side])),
        )];
        if !shared_target {
            fields.push(detail("target", display_output(&endpoint(&report.target))));
        }
        fields.push(detail("coverage", coverage_summary(report)));
        let collection = &report.collection;
        if let Some(time) = compact_local_window(
            Some(collection.started_unix_ms),
            Some(collection.finished_unix_ms),
        ) {
            fields.push(detail("time", time));
        }
        StackPanel::new().spacing(4.0).keyed_children(fields)
    }

    fn evidence(
        &self,
        index: usize,
        side: usize,
        tables: &ReadingPair<'_>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let local_timestamps = tables.local;
        let change = &self.model.changes()[index];
        let report = &self.model.reports()[side];
        let probe = &report.target.probes[change.probe];
        let sample = &report.collection.samples[change.probe];
        let heading = |key, label, focus| {
            Inspect {
                page: Arc::downgrade(&self.page.rows),
                change: index,
                side,
                focus,
                interval: None,
            }
            .heading(key, label, &probe.id, ctx)
        };
        let mut fields = vec![
            detail(
                "value",
                format!("{} · {}", SIDES[side], self.model.value(change, side)),
            ),
            detail("command", display_output(&probe.command)),
            detail(
                "sampling",
                sample
                    .fallback_source()
                    .map_or_else(|| display_output(&probe.sampling), fallback_label),
            ),
        ];
        if let Some(time) = compact_local_window(sample.started_unix_ms, sample.finished_unix_ms) {
            fields.push(detail("sample-time", time));
        }
        let pairs = self.model.observation_pairs(change, side);
        if !pairs.is_empty() {
            for pair in pairs {
                for (reading, row) in [(1, pair.first), (2, pair.second)] {
                    let line = row.stdout_line;
                    fields.push(heading(
                        format!("reading-label-{line}"),
                        format!("Reading {reading} · {} output line {line}", probe.id),
                        Focus::Stdout(line),
                    ));
                    fields.push(tables.view(
                        side,
                        &format!("reading-{line}"),
                        line,
                        row.text,
                        None,
                    ));
                }
            }
        } else if let Some((line, evidence)) = self.model.observation_line(change, side) {
            fields.push(heading(
                "evidence-label".into(),
                format!("{} output line {line}", probe.id),
                Focus::Stdout(line),
            ));
            fields.push(tables.view(
                side,
                "evidence",
                line,
                evidence,
                self.model.observation_metric(change, side),
            ));
        } else if !self.model.observation_pairs(change, 1 - side).is_empty() {
            fields.push(detail("check-status", check_status(report, change.probe)));
            fields.push(detail("unmatched", "No matching counter pair"));
        } else if !self.model.scope().includes_checks()
            || self.model.observation_metric(change, 1 - side).is_some()
        {
            fields.push(detail("check-status", check_status(report, change.probe)));
            fields.push(detail("unmatched", "No matching reading"));
        } else {
            fields.push(detail("check-status", check_status(report, change.probe)));
            for (key, label, output) in [
                ("stdout", "Output excerpt", &sample.stdout.text),
                ("stderr", "Standard error excerpt", &sample.stderr.text),
            ] {
                if !output.is_empty() {
                    let focus = if key == "stdout" {
                        Focus::Stdout(1)
                    } else {
                        Focus::Stderr(1)
                    };
                    fields.push(heading(format!("{key}-label"), label.into(), focus));
                    let output = if key == "stdout" && local_timestamps {
                        local_sample_output(report, change.probe, output)
                    } else {
                        output.as_str().into()
                    };
                    fields.push(selectable(key, &output));
                }
            }
            if sample.stdout.text.is_empty() && sample.stderr.text.is_empty() {
                fields.push(detail("no-output", "No output captured."));
            }
        }
        StackPanel::new().spacing(4.0).keyed_children(fields)
    }

    pub(super) fn openrouter_preview(&self) -> (String, Source) {
        let mut source = Source::new(&self.visit, self.swapped, self.model.scope());
        let mut preview = String::from("Linux performance triage comparison\n\n");
        let endpoint_matches = self.model.same_endpoint();
        preview.push_str(if endpoint_matches {
            "Same recorded SSH endpoint\n"
        } else {
            "Different recorded SSH endpoints\n"
        });
        for (side, report) in SIDES.into_iter().zip(self.model.reports()) {
            let _ = writeln!(preview, "{side}: {}", coverage_summary(report));
            for probe in 0..report.collection.samples.len() {
                if !check_complete(report, probe) {
                    let id = &report.target.probes[probe].id;
                    let _ = writeln!(preview, "{side} {id}: {}", check_status(report, probe));
                }
            }
        }
        if let Some(change) = self
            .selected
            .and_then(|index| self.model.changes().get(index))
        {
            let _ = writeln!(
                preview,
                "\nSelected evidence · {}",
                self.model.title(change)
            );
            for (side, label) in SIDES.into_iter().enumerate() {
                let report = &self.model.reports()[side];
                let probe = &report.target.probes[change.probe];
                let sample = &report.collection.samples[change.probe];
                let _ = writeln!(
                    preview,
                    "{label} {}: {}\nCommand: {}\nSampling: {}",
                    probe.id,
                    clip(&self.model.value(change, side), 192),
                    clip(&probe.command, 192),
                    sample
                        .fallback_source()
                        .map_or_else(|| clip(&probe.sampling, 192).to_owned(), fallback_label),
                );
                let pairs = self.model.observation_pairs(change, side);
                if !pairs.is_empty() {
                    for pair in pairs {
                        for (reading, row) in [(1, pair.first), (2, pair.second)] {
                            let _ = writeln!(
                                preview,
                                "{label} {} reading {reading}, stdout line {}: {}",
                                probe.id,
                                row.stdout_line,
                                clip(row.text, 512)
                            );
                        }
                    }
                } else if let Some((line, text)) = self.model.observation_line(change, side) {
                    if let Some(note) = reading::explanation(
                        report,
                        change.probe,
                        line,
                        self.model.observation_metric(change, side),
                    ) {
                        let _ = writeln!(preview, "{label} {} fields · {note}", probe.id);
                    }
                    let _ = writeln!(
                        preview,
                        "{label} {} stdout line {line}: {}",
                        probe.id,
                        clip(text, 512),
                    );
                } else if !self.model.scope().includes_checks()
                    || !self.model.observation_pairs(change, 1 - side).is_empty()
                {
                    // A missing resource has no source line. A general excerpt here
                    // would include other users and resources excluded by the filter.
                    let _ = writeln!(
                        preview,
                        "{label} {}: {} · No matching reading",
                        probe.id,
                        check_status(report, change.probe)
                    );
                } else {
                    for (stream, text) in [
                        ("stdout", &sample.stdout.text),
                        ("stderr", &sample.stderr.text),
                    ] {
                        if !text.is_empty() {
                            let _ = writeln!(
                                preview,
                                "{label} {} {stream} excerpt:\n{}",
                                probe.id,
                                clip(text, 512),
                            );
                        }
                    }
                }
            }
        }
        let scope = self.model.scope();
        let section = if scope == Scope::Summary {
            "Changes in check coverage and observations"
        } else {
            scope.list_label()
        };
        let _ = writeln!(preview, "\n{section}");
        if self.filtered.is_empty() {
            let _ = writeln!(preview, "{}", self.model.empty_result_message());
        }
        for index in self.selected.into_iter().chain(
            self.filtered
                .iter()
                .copied()
                .filter(|&i| Some(i) != self.selected),
        ) {
            let change = &self.model.changes()[index];
            let probe = &self.model.reports()[0].target.probes[change.probe];
            let metric = format!(
                "{} · {}: Before {} · After {}{}",
                probe.id,
                self.model.title(change),
                clip(&self.model.value(change, 0), 120),
                clip(&self.model.value(change, 1), 120),
                change
                    .delta
                    .as_ref()
                    .map_or_else(String::new, |delta| format!(" · {delta}")),
            );
            if !source.append(&mut preview, index, None, &metric) {
                preview.push_str("[Additional rows omitted from this preview]\n");
                break;
            }
            if self.selected == Some(index)
                && let Some(pair) = self.review_pair(change)
            {
                let interval = self.selected_interval.filter(|_| self.intervals_expanded);
                review_intervals::append(
                    &mut source,
                    &mut preview,
                    index,
                    &probe.id,
                    pair,
                    interval,
                );
            }
        }
        (preview, source)
    }

    pub(super) fn toolbar(
        &self,
        idle: bool,
        export_idle: bool,
        local_timestamps: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        use title_tools::toolbar_button;

        if self.editing_budget() {
            return View::empty();
        }
        let swap_revision = self.model.clone();
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                local_time_toggle(local_timestamps, ctx),
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .children((
                        toolbar_button(
                            "Swap reports",
                            "\u{e8ab}",
                            idle,
                            ctx.callback(move |_| {
                                message(Action::SwapComparison(swap_revision.clone()))
                            }),
                        ),
                        toolbar_button(
                            "Check comparison budgets…",
                            "\u{e9d5}",
                            idle,
                            budget::check(self.model.clone(), ctx),
                        ),
                        self.edit_limit_button(idle, ctx),
                        toolbar_button(
                            "Export comparison…",
                            "\u{e72d}",
                            idle && export_idle,
                            ctx.callback(|_| message(Action::ExportComparison)),
                        ),
                        toolbar_button(
                            "Save bundle…",
                            "\u{e74e}",
                            idle && export_idle,
                            ctx.callback(|_| message(Action::SaveComparisonBundle(None))),
                        ),
                        toolbar_button(
                            "Review comparison with OpenRouter…",
                            "\u{e8f2}",
                            idle,
                            ctx.callback(|_| message(Action::OpenRouterComparison)),
                        ),
                    )),
            ))
    }

    fn filters(&self, idle: bool, width: f64, ctx: &ViewContext<TerminalApp>) -> View {
        // Allow room for the longest view name, the search box and the checkbox.
        // Keep the same controls when resizing so the edit retains focus.
        let wide = width >= 560.0;
        let scope_revision = self.model.clone();
        let search_visit = self.visit.clone();
        let toggle_visit = self.visit.clone();
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .rows([GridLength::Auto, GridLength::Auto])
            .column_spacing(8.0)
            .row_spacing(if wide { 0.0 } else { 8.0 })
            .children((
                ComboBox::new()
                    .grid_column_span(if wide { 1 } else { 2 })
                    .automation_name("Triage comparison view")
                    .is_enabled(idle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .items_source(Scope::CHOICES.map(|(label, _)| label))
                    .selected_index(
                        Scope::CHOICES
                            .iter()
                            .position(|(_, scope)| *scope == self.model.scope()),
                    )
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.and_then(|index| Scope::CHOICES.get(index)).map_or(
                            Message::ControlIdle,
                            |(_, scope)| {
                                message(Action::ComparisonScope(scope_revision.clone(), *scope))
                            },
                        )
                    })),
                Grid::new()
                    .grid_row(if wide { 0 } else { 1 })
                    .grid_column(if wide { 1 } else { 0 })
                    .grid_column_span(if wide { 1 } else { 2 })
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBox::new()
                            .automation_name("Filter triage comparisons")
                            .automation_id(crate::input::TRIAGE_COMPARISON_FILTER_TAG)
                            .is_enabled(idle)
                            .placeholder_text("Filter comparisons")
                            .text(&self.filter.query)
                            .on_text_changed(ctx.callback(move |query| {
                                message(Action::ComparisonFilter(
                                    search_visit.clone(),
                                    EditFilter::Query(query),
                                ))
                            })),
                        CheckBox::new()
                            .grid_column(1)
                            .automation_name("Changes only")
                            .is_enabled(idle)
                            .is_checked(self.filter.changes_only)
                            .on_is_checked_changed(ctx.callback(move |value| {
                                message(Action::ComparisonFilter(
                                    toggle_visit.clone(),
                                    EditFilter::ChangesOnly(value),
                                ))
                            }))
                            .content("Changes only"),
                    )),
            ))
    }

    pub fn fields(
        &self,
        app: &TerminalApp,
        idle: bool,
        local_timestamps: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if let Some(editor) = &self.editor {
            return editor.fields(idle, ctx);
        }
        let shared = self.model.same_endpoint();
        let target = if shared {
            let plan = &self.model.reports()[0].target;
            display_output(&format!(
                "{} · Host key {}",
                w11term::diagnostic_text::ssh_endpoint(&plan.user, &plan.host, plan.port),
                plan.host_key_fingerprint,
            ))
        } else {
            "Different SSH targets or host keys · Check both sources".to_owned()
        };
        let mut fields = vec![
            detail("compare-target", target),
            KeyedView::new(
                "compare-sources",
                columns(self.source(0, shared), self.source(1, shared)),
            ),
        ];
        if let Some(review) = &self.budgets {
            fields.extend(review.fields(idle, app.export.pending.is_none(), ctx));
        }
        fields.push(KeyedView::new(
            "compare-filter",
            self.filters(idle, width, ctx),
        ));
        if self.filtered.is_empty() {
            fields.push(detail("compare-empty", self.model.empty_result_message()));
            return fields;
        }
        if self.filtered.len() != self.model.changes().len() {
            fields.push(detail(
                "compare-count",
                format!(
                    "Showing {} of {} rows",
                    self.filtered.len(),
                    self.model.changes().len()
                ),
            ));
        }
        fields.extend(self.page.controls(self.filtered.len(), idle, ctx));
        let marker = self.page.rows.clone();
        let selected = self
            .selected
            .and_then(|row| self.page.rows.iter().position(|&index| index == row));
        fields.push(KeyedView::new(
            "compare-changes",
            ListView::new()
                .automation_name(self.model.scope().list_label())
                .max_height(240.0)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::ComparisonChange(marker.clone(), index))
                    })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    self.page.rows.iter().map(|&index| {
                        let change = &self.model.changes()[index];
                        let mut title = self.model.title(change);
                        if let Some(delta) = change.delta {
                            let _ = write!(title, " · {delta}");
                        } else if self.model.scope() == Scope::Overview && !change.changed {
                            let _ = write!(title, " · Both {}", self.model.value(change, 0));
                        }
                        KeyedView::new(
                            index.to_string(),
                            ListViewItem::new().automation_name(&title).content(
                                TextBlock::new()
                                    .text(title)
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                        )
                    }),
                ),
        ));
        if let Some(index) = self.selected.filter(|&i| i < self.model.changes().len()) {
            let change = &self.model.changes()[index];
            let lines = [0, 1].map(|side| {
                let pairs = self.model.observation_pairs(change, side);
                if pairs.is_empty() {
                    self.model
                        .observation_line(change, side)
                        .map(|(n, _)| n)
                        .into_iter()
                        .collect()
                } else {
                    pairs
                        .iter()
                        .flat_map(|pair| [pair.first.stdout_line, pair.second.stdout_line])
                        .collect()
                }
            });
            let tables = ReadingPair::new(
                self.model.reports(),
                change.probe,
                lines,
                local_timestamps,
                reading::Layout::paired(width, false),
            );
            fields.push(KeyedView::new(
                "compare-evidence",
                columns(
                    self.evidence(index, 0, &tables, ctx),
                    self.evidence(index, 1, &tables, ctx),
                ),
            ));
            if let Some(metric) = self.interval_metric() {
                let title = interval_title(metric);
                let visit = self.visit.clone();
                fields.push(KeyedView::new(
                    "compare-intervals",
                    Expander::new()
                        .automation_name(title)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_expanded(self.intervals_expanded)
                        .on_is_expanded_changed(ctx.callback(move |expanded| {
                            message(Action::ComparisonIntervalsExpanded(visit.clone(), expanded))
                        }))
                        .slots([
                            SlotView::new(ExpanderSlot::Header, TextBlock::new().text(title)),
                            SlotView::new(
                                ExpanderSlot::Content,
                                self.interval_view(index, idle, local_timestamps, width, ctx),
                            ),
                        ]),
                ));
            }
            if let Some(table) = self.column_expander(app, index, idle, width, ctx) {
                fields.push(table);
            }
        }
        fields
    }

    fn interval_view(
        &self,
        index: usize,
        idle: bool,
        local_timestamps: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if !self.intervals_expanded {
            return View::empty();
        }
        let change = &self.model.changes()[index];
        let Some(pair) = self.model.interval_pair(change) else {
            return View::empty();
        };
        let count = pair.sides[0].reported().max(pair.sides[1].reported());
        let selected = self.selected_interval.filter(|&n| (1..=count).contains(&n));
        let change_label = selected.map_or_else(View::empty, |n| {
            TextBlock::new()
                .text(pair.change_label(n))
                .text_wrapping(TextWrapping::Wrap)
                .into()
        });
        let long = count > MAX_INLINE_INTERVALS;
        let picker = match &pair.sides[0] {
            Intervals::Process(_) => "Process CPU interval",
            Intervals::Metric(_) => "Measurement interval",
        };
        let page = self.page.rows.clone();
        let pick = ctx.callback(move |interval: Option<usize>| {
            message(Action::ComparisonIntervalSelected(
                page.clone(),
                index,
                interval,
            ))
        });
        let chart = interval_chart::view(&pair, selected, idle.then_some(&pick));
        let [before, after] = pair.sides;
        let controls = if long {
            interval_chart::navigator(count, selected, idle, pick)
        } else {
            ComboBox::new()
                .automation_name(picker)
                .is_enabled(idle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .items_source(
                    std::iter::once("All intervals".into())
                        .chain((1..=count).map(|interval| format!("Interval {interval}"))),
                )
                .selected_index(selected.unwrap_or(0))
                .on_selection_changed(move |index: Option<usize>| {
                    if let Some(index) = index.filter(|&index| index <= count) {
                        let _ = pick.call((index > 0).then_some(index));
                    }
                })
                .into()
        };
        // A long chart always covers the whole series. Only create controls
        // for one selected pair, including for imported pidstat timelines.
        let detail = if long && selected.is_none() {
            columns(
                TextBlock::new()
                    .text(before.coverage_label(SIDES[0]))
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
                TextBlock::new()
                    .text(after.coverage_label(SIDES[1]))
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            )
        } else {
            self.interval_columns(
                index,
                [before, after],
                selected,
                local_timestamps,
                width,
                ctx,
            )
        };
        StackPanel::new()
            .spacing(10.0)
            .children((chart, controls, change_label, detail))
    }

    fn interval_columns(
        &self,
        index: usize,
        intervals: [Intervals<'_>; 2],
        selected: Option<usize>,
        local_timestamps: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let change = &self.model.changes()[index];
        let rows = intervals.each_ref().map(|series| {
            series
                .readings_for(local_timestamps, selected)
                .collect::<Vec<_>>()
        });
        let lines = rows
            .each_ref()
            .map(|rows| rows.iter().map(|row| row.stdout_line).collect());
        let tables = ReadingPair::new(
            self.model.reports(),
            change.probe,
            lines,
            local_timestamps,
            reading::Layout::paired(width, true),
        );
        let [before, after] = [0, 1].map(|side| {
            let report = &self.model.reports()[side];
            let intervals = &intervals[side];
            let mut fields = vec![detail("coverage", intervals.coverage_label(SIDES[side]))];
            let metric = self.model.observation_metric(change, side);
            for row in &rows[side] {
                let key = format!("interval-{}", row.interval);
                // Keep the unfiltered list compact. Only the paired selection
                // has inspection actions, and only on sides with a real sample.
                fields.push(if selected.is_some() {
                    Inspect {
                        page: Arc::downgrade(&self.page.rows),
                        change: index,
                        side,
                        focus: Focus::Stdout(row.stdout_line),
                        interval: Some(row.interval),
                    }
                    .heading(
                        key,
                        row.label.clone(),
                        &report.target.probes[change.probe].id,
                        ctx,
                    )
                } else {
                    detail(key, row.label.clone())
                });
                fields.push(tables.view(
                    side,
                    &format!("source-{}", row.interval),
                    row.stdout_line,
                    row.text,
                    metric,
                ));
            }
            if let Some(interval) = selected
                && fields.len() == 1
            {
                let status = if interval <= intervals.reported() {
                    unobserved(intervals)
                } else {
                    OUTSIDE_INTERVALS
                };
                fields.push(detail(
                    "interval-gap",
                    format!("{} · Interval {interval} · {status}", SIDES[side]),
                ));
            }
            StackPanel::new().spacing(4.0).keyed_children(fields)
        });
        columns(before, after)
    }
}

fn columns(before: View, after: View) -> View {
    Grid::new()
        .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
        .column_spacing(12.0)
        .children((
            Border::new().content(before),
            Border::new().grid_column(1).content(after),
        ))
}

type RowFields<'a> = std::collections::BTreeMap<usize, Vec<(&'a str, &'a str)>>;

// Prepare both sides before drawing either. Each stream walks to the
// applicable header once, even with many intervals or a kernel counter pair.
struct ReadingPair<'a> {
    reports: &'a [Arc<TriageReport>; 2],
    probe: usize,
    local: bool,
    rows: [RowFields<'a>; 2],
    layout: reading::Layout<'a>,
}

impl<'a> ReadingPair<'a> {
    fn new(
        reports: &'a [Arc<TriageReport>; 2],
        probe: usize,
        mut lines: [Vec<usize>; 2],
        local: bool,
        mut layout: reading::Layout<'a>,
    ) -> Self {
        let rows: [RowFields<'a>; 2] = [0, 1].map(|side| {
            let lines = &mut lines[side];
            lines.sort_unstable();
            lines.dedup();
            let sample = &reports[side].collection.samples[probe];
            let columns = sample.reading_columns_at(lines.iter().copied());
            lines
                .iter()
                .copied()
                .zip(columns)
                .filter_map(|(n, fields)| {
                    let fields = fields?;
                    layout.include(reading::data_fields(sample, &fields).1);
                    Some((n, fields))
                })
                .collect()
        });
        if reports[0].target.probes[probe].command == reports[1].target.probes[probe].command
            && let [Some(left), Some(right)] = [0, 1].map(|side| {
                let sample = &reports[side].collection.samples[probe];
                if sample.fallback_source().is_some() {
                    return None;
                }
                let fields = rows[side].values().next()?;
                Some(reading::data_fields(sample, fields).1)
            })
        {
            layout.match_headings([left, right]);
        }
        Self {
            reports,
            probe,
            local,
            rows,
            layout,
        }
    }

    fn view(
        &self,
        side: usize,
        key: &str,
        line: usize,
        raw: &str,
        metric: Option<TriageMetric>,
    ) -> KeyedView {
        let report = &self.reports[side];
        let sample = &report.collection.samples[self.probe];
        let Some(fields) = self.rows[side].get(&line) else {
            return raw_reading(key, report, self.probe, raw, self.local);
        };
        let clock = self
            .local
            .then(|| w11term::triage_comparison::local_observation_time(sample, raw))
            .flatten();
        reading::table(key, sample, fields, clock.as_deref(), metric, &self.layout)
    }
}

fn raw_reading(
    key: &str,
    report: &TriageReport,
    probe: usize,
    raw: &str,
    local: bool,
) -> KeyedView {
    let text = if local {
        local_sample_output(report, probe, raw)
    } else {
        raw.into()
    };
    selectable(key, &text)
}

fn selectable(key: &str, output: &str) -> KeyedView {
    let excerpt = output.char_indices().nth(2048).map_or_else(
        || display_output(output),
        |(end, _)| format!("{}…", display_output(&output[..end])),
    );
    KeyedView::new(
        key,
        TextBlock::new()
            .text(excerpt)
            .text_wrapping(TextWrapping::Wrap)
            .is_text_selection_enabled(true),
    )
}
