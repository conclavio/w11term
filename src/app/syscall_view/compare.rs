use super::*;
use trace::{
    Comparison, ComparisonAlignment, ComparisonKind, ComparisonRow, ComparisonScope,
    ComparisonSearchResults, ComparisonTimeWindow, ComparisonTimingAnchor, TimingThresholds,
    duration_delta_ms as delta,
};

mod aggregate;
mod coverage;
mod process_scope;
mod report;
mod restore;
mod time_window;
mod timing;
mod timing_picker;

const ROWS: usize = 40;
fn limit_notice(compare: &Comparison, include_timing: bool) -> Option<&'static str> {
    if compare.limited_for(false) {
        Some("Comparison reached its descriptor or change limit. Some evidence may be missing.")
    } else if include_timing && compare.timing_limited() {
        Some("Comparison reached its timing-only change limit. Some timing evidence is omitted.")
    } else {
        None
    }
}

pub enum Action {
    Open(TabId),
    OpenRepeat(TabId),
    Swap(TabId),
    Rebuilt(TabId, Arc<()>, Result<RebuiltComparison, &'static str>),
    Back(TabId),
    Ready(TabId, Arc<()>, Result<Option<Arc<Comparison>>, String>),
    Select(TabId, Arc<Comparison>, usize),
    Page(TabId, bool),
    Evidence(TabId, bool),
    OpenEvidence(TabId, usize),
    SetTimingAnchor(TabId),
    ClearTimingAnchor(TabId),
    TimingPicker(timing_picker::Action),
    Timing(TabId, bool),
    Kind(TabId, Option<ComparisonKind>),
    Alignment(TabId, Option<ComparisonAlignment>),
    ProcessFilterExpanded(TabId, bool),
    ProcessFilterInput(TabId, usize, String),
    ApplyProcessFilter(TabId),
    TimingThreshold(TabId, usize, String),
    ApplyTimingThresholds(TabId),
    TimeWindowExpanded(TabId, bool),
    TimeWindowBound(TabId, usize, String),
    ApplyTimeWindow(TabId),
    Query(TabId, String),
    Filter(TabId),
    Filtered(
        TabId,
        Arc<()>,
        Option<ComparisonTimingAnchor>,
        Result<AppliedFilter, String>,
    ),
    Export(TabId),
    Restore(restore::Action),
    OpenRouter(TabId, bool),
    Aggregate(aggregate::Action),
    Coverage(coverage::Action),
}

#[derive(Clone, Default)]
struct FilterSpec {
    query: String,
    window: Option<ComparisonTimeWindow>,
}

impl FilterSpec {
    fn is_empty(&self) -> bool {
        self.query.is_empty() && self.window.is_none()
    }

    fn search(self, compare: &Comparison, anchor: Option<ComparisonTimingAnchor>) -> AppliedFilter {
        let scope = ComparisonScope::new(true, None).with_time_window(self.window);
        let results = compare.search_evidence(&self.query, scope, anchor);
        AppliedFilter {
            spec: self,
            results,
        }
    }
}

pub struct AppliedFilter {
    spec: FilterSpec,
    results: ComparisonSearchResults,
}

enum FilterEdit {
    Text,
    Window,
    Anchor(Option<ComparisonTimingAnchor>),
}

pub struct RebuiltComparison {
    compare: Arc<Comparison>,
    applied: Option<AppliedFilter>,
    anchor: Option<ComparisonTimingAnchor>,
    selection: Option<(usize, usize)>,
    swapped: bool,
}

#[derive(Clone, Copy)]
enum Rebuild {
    Swap,
    Timing,
}

#[derive(Default)]
pub(super) struct ViewState {
    pub(super) open: bool,
    compare: Option<Arc<Comparison>>,
    timing: bool,
    change_kind: Option<ComparisonKind>,
    alignment: Option<ComparisonAlignment>,
    process_filter: process_scope::Draft,
    timing_input: timing::Draft,
    time_window_input: time_window::Draft,
    query: String,
    applied: Option<AppliedFilter>,
    visible: Vec<usize>,
    page: usize,
    selected: Option<usize>,
    sample: usize,
    anchor: Option<ComparisonTimingAnchor>,
    aggregate: aggregate::ViewState,
    timing_picker: timing_picker::ViewState,
    coverage_expanded: bool,
}

fn message(action: Action) -> Message {
    send(super::Action::Compare(action))
}

enum Input {
    Picker {
        working: Arc<Trace>,
        owner: usize,
    },
    Saved {
        before: TraceInput,
        after: TraceInput,
    },
    Loaded {
        working: Arc<Trace>,
        failing: Arc<Trace>,
    },
}

impl TerminalApp {
    pub(in crate::app) fn compare_saved_syscall_traces(
        &mut self,
        before: TraceInput,
        after: TraceInput,
        ctx: &ComponentContext<Self>,
    ) {
        let tab = self.new_syscall_viewer(Box::default(), ctx);
        self.read_trace_comparison(tab, Input::Saved { before, after }, ctx);
    }

    pub(super) fn syscall_compare_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open(tab) => self.open_trace_comparison(tab, ctx),
            Action::OpenRepeat(tab) => self.open_repeat_trace_comparison(tab, ctx),
            Action::Swap(tab) => self.rebuild_syscall_comparison(tab, Rebuild::Swap, ctx),
            Action::ApplyTimingThresholds(tab) => {
                self.rebuild_syscall_comparison(tab, Rebuild::Timing, ctx)
            }
            Action::Aggregate(action) => self.syscall_aggregate_action(action, ctx),
            Action::Coverage(action) => self.syscall_coverage_action(action, ctx),
            Action::TimingPicker(action) => self.syscall_timing_picker_action(action, ctx),
            Action::Restore(action) => self.syscall_restore_settings_action(action, ctx),
            Action::Rebuilt(tab, ticket, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                {
                    match result {
                        Ok(rebuilt) => {
                            let state = &mut page.comparison;
                            if state.anchor.is_some() && rebuilt.anchor.is_none() {
                                page.status = Some(
                                    "The timing reference is unavailable in this comparison."
                                        .into(),
                                );
                            }
                            state.compare = Some(rebuilt.compare);
                            state.applied = rebuilt.applied;
                            state.anchor = rebuilt.anchor;
                            state.timing_picker = Default::default();
                            if rebuilt.swapped {
                                state.aggregate = Default::default();
                                state.process_filter.swap();
                            }
                            state.select(rebuilt.selection.map(|(row, _)| row));
                            if let Some((_, sample)) = rebuilt.selection {
                                state.sample = sample;
                            }
                            state.filter(state.scope().time_window().is_some());
                        }
                        Err(error) => page.status = Some(error.into()),
                    }
                }
            }
            Action::Ready(tab, ticket, result) => {
                if let Some(AppTab {
                    page: Page::SyscallTrace(page),
                    ..
                }) = self.tabs.get_mut(tab)
                    && page.finish(&ticket)
                {
                    self.diagnostic_control.finish(&ticket, &result);
                    match result {
                        Ok(Some(comparison)) => {
                            let [working, failing] = comparison.traces().clone();
                            let sides = [working.paths(), failing.paths()];
                            let before = if page.loaded.is_none() {
                                page.load(working.clone());
                                Some(working)
                            } else {
                                None
                            };
                            let state = &mut page.comparison;
                            *state = ViewState {
                                open: true,
                                compare: Some(comparison),
                                ..Default::default()
                            };
                            state.filter(false);
                            if let Some(before) = before {
                                self.remember_syscall_trace(&before, None, ctx);
                            }
                            self.remember_syscall_trace(&failing, None, ctx);
                            self.remember_diagnostic_comparison(
                                w11term::diagnostic_history::Kind::SyscallTrace,
                                sides,
                                ctx,
                            );
                        }
                        Ok(None) => (),
                        Err(error) => page.status = Some(error),
                    }
                } else {
                    self.diagnostic_control.cancel(&ticket);
                }
            }
            Action::Back(tab) => {
                if let Some(page) = self.syscall_page(tab).filter(|page| page.pending.is_none())
                    && let Some(working) = page.comparison.working().cloned()
                {
                    if page
                        .loaded
                        .as_ref()
                        .is_some_and(|trace| Arc::ptr_eq(trace, &working))
                    {
                        page.comparison.open = false;
                    } else {
                        page.capture.activity = None;
                        page.load(working);
                    }
                }
            }
            Action::Select(tab, comparison, index) => {
                if let Some(state) = self.comparison_input(tab)
                    && state
                        .compare
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &comparison))
                    && state.page_rows().contains(&index)
                    && state.selected != Some(index)
                {
                    state.select(Some(index));
                }
            }
            Action::Page(tab, next) => {
                if let Some(state) = self.comparison_input(tab) {
                    let page = step(state.page, state.visible.len().div_ceil(ROWS), next);
                    if page != state.page {
                        state.page = page;
                        state.select(state.visible.get(page * ROWS).copied());
                    }
                }
            }
            Action::Evidence(tab, next) => {
                if let Some(state) = self.comparison_input(tab)
                    && let Some((_, row)) = state.current()
                {
                    state.sample = step(state.sample, row.evidence_count(), next);
                }
            }
            Action::OpenEvidence(tab, side) => self.open_syscall_evidence(tab, side, ctx),
            Action::SetTimingAnchor(tab) => {
                if let Some(state) = self.comparison_input(tab)
                    && let Some(anchor) = state.selected_timing_anchor()
                {
                    self.filter_trace_comparison(tab, FilterEdit::Anchor(Some(anchor)), ctx);
                }
            }
            Action::ClearTimingAnchor(tab) => {
                self.filter_trace_comparison(tab, FilterEdit::Anchor(None), ctx)
            }
            Action::Timing(tab, enabled) => {
                if let Some(state) = self.comparison_input(tab)
                    && state.timing != enabled
                {
                    state.timing = enabled;
                    if !enabled && state.change_kind == Some(ComparisonKind::Timing) {
                        state.change_kind = None;
                    }
                    state.filter(false);
                }
            }
            Action::Kind(tab, kind) => {
                if let Some(state) = self.comparison_input(tab)
                    && state.change_kind != kind
                {
                    state.change_kind = kind;
                    state.timing = state.scope().include_timing();
                    state.filter(false);
                }
            }
            Action::Alignment(tab, alignment) => {
                if let Some(state) = self.comparison_input(tab)
                    && state.alignment != alignment
                {
                    state.alignment = alignment;
                    state.filter(false);
                }
            }
            Action::ProcessFilterExpanded(tab, expanded) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.process_filter.expanded = expanded;
                }
            }
            Action::ProcessFilterInput(tab, side, input) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.process_filter.update(side, input);
                }
            }
            Action::ApplyProcessFilter(tab) => {
                if let Some(page) = self.comparison_page(tab)
                    && let Some(compare) = &page.comparison.compare
                {
                    match page.comparison.process_filter.apply(compare) {
                        Ok(()) => {
                            page.comparison.filter(false);
                            page.status = None;
                        }
                        Err(error) => page.status = Some(error.to_string()),
                    }
                }
            }
            Action::TimingThreshold(tab, index, text) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.timing_input.update(index, text);
                }
            }
            Action::TimeWindowExpanded(tab, expanded) => {
                if self.tabs.active_id() == Some(tab)
                    && let Some(page) = self.syscall_page(tab)
                    && page.comparison.open
                {
                    page.comparison.time_window_input.expanded = expanded;
                }
            }
            Action::TimeWindowBound(tab, index, text) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.time_window_input.update(index, text);
                }
            }
            Action::ApplyTimeWindow(tab) => {
                self.filter_trace_comparison(tab, FilterEdit::Window, ctx)
            }
            Action::Query(tab, text) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.query = text.chars().take(trace::MAX_QUERY_CHARS).collect();
                }
            }
            Action::Filter(tab) => self.filter_trace_comparison(tab, FilterEdit::Text, ctx),
            Action::Filtered(tab, ticket, anchor, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                {
                    match result {
                        Ok(filter) => {
                            page.comparison.anchor = anchor;
                            page.comparison.applied = Some(filter);
                            page.comparison.filter(true);
                        }
                        Err(error) => page.status = Some(error),
                    }
                }
            }
            Action::Export(tab) => {
                if self.tabs.active_id() == Some(tab)
                    && self.export.pending.is_none()
                    && let Some(snapshot) = self
                        .comparison_input(tab)
                        .and_then(|state| report::Snapshot::capture(state))
                {
                    self.begin_comparison_export(
                        text_export::Subject::SyscallComparison,
                        move |file, format| match format {
                            file_picker::ComparisonFormat::Text => snapshot.write(file),
                            file_picker::ComparisonFormat::Json => snapshot.write_json(file),
                        },
                        ctx,
                    );
                }
            }
            Action::OpenRouter(tab, use_aliases) => {
                if self.tabs.active_id() == Some(tab)
                    && let Some((text, source)) = self
                        .comparison_input(tab)
                        .and_then(|state| state.openrouter_preview(use_aliases))
                {
                    self.review_syscall_comparison_with_openrouter(tab, text, source, ctx);
                }
            }
        }
    }

    fn comparison_input(&mut self, tab: TabId) -> Option<&mut ViewState> {
        self.comparison_page(tab).map(|page| &mut page.comparison)
    }

    pub(in crate::app) fn selected_syscall_pair(
        &self,
        tab: TabId,
        expected: &std::sync::Weak<Comparison>,
    ) -> Option<(usize, usize)> {
        let Page::SyscallTrace(page) = &self.tabs.get(tab)?.page else {
            return None;
        };
        let state = &page.comparison;
        let index = state.selected?;
        self.reviewed_syscall_page(tab, expected, index, state.sample)?;
        Some((index, state.sample))
    }

    pub(in crate::app) fn syscall_pair_attachment(
        &mut self,
        tab: TabId,
        earlier: &openrouter_assistance::syscalls::Source,
    ) -> Option<(String, openrouter_assistance::syscalls::Source)> {
        self.comparison_input(tab)?.pair_attachment(earlier)
    }

    pub(in crate::app) fn reviewed_syscall_page(
        &self,
        tab: TabId,
        expected: &std::sync::Weak<Comparison>,
        index: usize,
        sample: usize,
    ) -> Option<usize> {
        let Page::SyscallTrace(page) = &self.tabs.get(tab)?.page else {
            return None;
        };
        let state = &page.comparison;
        if page.pending.is_some() || !state.open || state.aggregate.open || state.timing_picker.open
        {
            return None;
        }
        let current = state.compare.as_ref()?;
        if !std::sync::Weak::ptr_eq(&Arc::downgrade(current), expected)
            || sample >= current.rows().get(index)?.evidence_count()
        {
            return None;
        }
        Some(state.visible.binary_search(&index).ok()? / ROWS)
    }

    pub(in crate::app) fn show_reviewed_syscall(
        &mut self,
        tab: TabId,
        expected: &std::sync::Weak<Comparison>,
        index: usize,
        sample: usize,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(page) = self.reviewed_syscall_page(tab, expected, index, sample)
            && let Some(state) = self.comparison_input(tab)
        {
            state.page = page;
            state.selected = Some(index);
            state.sample = sample;
            self.tabs.select(tab);
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }

    fn comparison_page(&mut self, tab: TabId) -> Option<&mut PageState> {
        self.syscall_page(tab).filter(|page| {
            page.comparison.open
                && !page.comparison.aggregate.open
                && !page.comparison.timing_picker.open
                && page.pending.is_none()
        })
    }

    fn rebuild_syscall_comparison(
        &mut self,
        tab: TabId,
        operation: Rebuild,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(page) = self
            .syscall_page(tab)
            .filter(|page| page.comparison.open && page.pending.is_none())
        else {
            return;
        };
        let state = &page.comparison;
        let Some(compare) = &state.compare else {
            return;
        };
        let swapping = matches!(operation, Rebuild::Swap);
        let thresholds = match operation {
            Rebuild::Swap => compare.timing_thresholds(),
            Rebuild::Timing if state.timing => match state.timing_input.parse() {
                Ok(value) if value != compare.timing_thresholds() => value,
                Ok(_) => return,
                Err(error) => {
                    page.status = Some(error.to_string());
                    return;
                }
            },
            Rebuild::Timing => return,
        };
        let selected_event = (!swapping)
            .then(|| {
                let (_, row) = state.current()?;
                [0, 1].into_iter().find_map(|side| {
                    compare
                        .event(row, side, state.sample)
                        .map(|event| (side, event))
                })
            })
            .flatten();
        let mut traces = compare.traces().clone();
        let mut sources = state.anchor_sources();
        if swapping {
            traces.swap(0, 1);
            if let Some(sources) = &mut sources {
                sources.swap(0, 1);
            }
        }
        let filter = state.applied.as_ref().map(|filter| filter.spec.clone());
        let ticket = page.begin(if swapping {
            "Comparing syscall traces with the runs swapped…"
        } else {
            "Applying syscall timing thresholds…"
        });
        let rejected = message(Action::Rebuilt(
            tab,
            ticket.clone(),
            Err("Trace comparison worker unavailable"),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Err("Rebuilding the syscall comparison was cancelled")
                } else {
                    let [working, failing] = traces;
                    let compare =
                        Arc::new(Comparison::build_with_timing(working, failing, thresholds));
                    let anchor =
                        sources.and_then(|sources| compare.timing_anchor_for_sources(sources));
                    let applied = filter.map(|filter| filter.search(&compare, anchor));
                    let selection = selected_event
                        .and_then(|(side, event)| compare.evidence_position(side, event));
                    Ok(RebuiltComparison {
                        compare,
                        applied,
                        anchor,
                        selection,
                        swapped: swapping,
                    })
                };
                message(Action::Rebuilt(tab, ticket, result))
            },
            rejected,
        );
    }

    fn open_syscall_evidence(&mut self, tab: TabId, side: usize, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some((trace, event)) = self.comparison_input(tab).and_then(|state| {
            let (comparison, row) = state.current()?;
            let trace = comparison.traces().get(side)?.clone();
            let event = comparison.event(row, side, state.sample)?;
            Some((trace, event))
        }) else {
            return;
        };
        let mut page = Box::<PageState>::default();
        if page.load_evidence(trace, event).is_some() {
            self.new_syscall_viewer(page, ctx);
        }
    }

    fn filter_trace_comparison(
        &mut self,
        tab: TabId,
        edit: FilterEdit,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(page) = self
            .syscall_page(tab)
            .filter(|page| page.comparison.open && page.pending.is_none())
        else {
            return;
        };
        let state = &mut page.comparison;
        let mut filter = state
            .applied
            .as_ref()
            .map_or_else(FilterSpec::default, |filter| filter.spec.clone());
        let mut anchor = state.anchor;
        match edit {
            FilterEdit::Text => filter.query = state.query.trim().to_owned(),
            FilterEdit::Window => match state.time_window_input.parse() {
                Ok(window) => filter.window = window,
                Err(error) => {
                    page.status = Some(error.to_string());
                    return;
                }
            },
            FilterEdit::Anchor(new_anchor) => {
                if state.anchor == new_anchor {
                    return;
                }
                if filter.window.is_none() {
                    state.anchor = new_anchor;
                    return;
                }
                anchor = new_anchor;
            }
        }
        if filter.is_empty() {
            state.applied = None;
            state.filter(false);
            page.status = None;
            return;
        }
        let Some(compare) = state.compare.clone() else {
            return;
        };
        let ticket = page.begin("Filtering syscall changes…");
        let rejected = message(Action::Filtered(
            tab,
            ticket.clone(),
            anchor,
            Err("Syscall comparison filter worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Err("Filtering syscall changes was cancelled".into())
                } else {
                    Ok(filter.search(&compare, anchor))
                };
                message(Action::Filtered(tab, ticket, anchor, result))
            },
            rejected,
        );
    }

    fn open_trace_comparison(&mut self, tab: TabId, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(working) = self
            .syscall_page(tab)
            .and_then(|page| page.comparison.working().or(page.loaded.as_ref()).cloned())
        else {
            return;
        };
        self.read_trace_comparison(tab, Input::Picker { working, owner }, ctx);
    }

    fn open_repeat_trace_comparison(&mut self, tab: TabId, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some((working, failing)) = self
            .syscall_page(tab)
            .filter(|page| page.pending.is_none() && !page.capture.open)
            .and_then(|page| page.report.repeat_source.clone().zip(page.loaded.clone()))
        else {
            return;
        };
        let comparison = self.new_syscall_viewer(Box::default(), ctx);
        self.read_trace_comparison(comparison, Input::Loaded { working, failing }, ctx);
    }

    fn read_trace_comparison(&mut self, tab: TabId, input: Input, ctx: &ComponentContext<Self>) {
        let Some(page) = self.syscall_page(tab).filter(|page| page.pending.is_none()) else {
            return;
        };
        let status = match &input {
            Input::Picker { .. } => "Opening the failing trace and comparing syscall sequences…",
            Input::Saved { .. } => "Comparing saved syscall traces…",
            Input::Loaded { .. } => "Comparing the original and repeated syscall traces…",
        };
        let ticket = page.begin(status);
        let rejected = message(Action::Ready(
            tab,
            ticket.clone(),
            Err("Trace comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let (working, failing_input) = match input {
                        Input::Picker { working, owner } => {
                            let initial = working.first_path().to_owned();
                            let files = file_picker::pick_paths(
                                owner,
                                file_picker::Purpose::OpenSyscallTrace(initial),
                            )?;
                            (working, files.into())
                        }
                        Input::Saved { before, after } => (
                            Arc::new(before.open().context("Opening the baseline trace")?),
                            after,
                        ),
                        Input::Loaded { working, failing } => {
                            return Ok(Some(Arc::new(Comparison::build(working, failing))));
                        }
                    };
                    if failing_input.paths.is_empty() || scope.is_cancelled() {
                        return Ok(None);
                    }
                    let failing = Arc::new(
                        failing_input
                            .open()
                            .context("Opening the comparison trace")?,
                    );
                    Ok(Some(Arc::new(Comparison::build(working, failing))))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Ready(tab, ticket, result))
            },
            rejected,
        );
    }
}

impl ViewState {
    pub(super) fn back_action(&self, tab: TabId) -> Action {
        if self.aggregate.open {
            Action::Aggregate(aggregate::Action::Back(tab))
        } else if self.timing_picker.open {
            Action::TimingPicker(timing_picker::Action::Back(tab))
        } else {
            Action::Back(tab)
        }
    }

    fn scope(&self) -> ComparisonScope {
        ComparisonScope::new(self.timing, self.change_kind)
            .with_alignment(self.alignment)
            .with_time_window(self.applied.as_ref().and_then(|filter| filter.spec.window))
            .with_pids(self.process_filter.applied())
    }

    fn filter_active(&self) -> bool {
        self.applied.is_some()
            || self.change_kind.is_some()
            || self.alignment.is_some()
            || self.process_filter.applied().iter().any(Option::is_some)
    }

    fn anchor_sources(&self) -> Option<[(usize, u32); 2]> {
        let anchor = self.anchor?;
        let compare = self.compare.as_ref()?;
        let source = |side: usize| {
            let raw = compare.traces()[side].events()[anchor.event(side)]
                .originals()
                .next()?;
            Some((raw.source_number(), raw.line))
        };
        Some([source(0)?, source(1)?])
    }

    pub(super) fn working(&self) -> Option<&Arc<Trace>> {
        self.compare
            .as_ref()
            .filter(|_| self.open)
            .map(|compare| &compare.traces()[0])
    }

    fn filter(&mut self, prefer_match: bool) {
        let Some(compare) = &self.compare else { return };
        let scope = self.scope();
        let show = |&index: &usize| compare.row_in_scope(index, scope);
        self.visible = if let Some(filter) = &self.applied {
            filter
                .results
                .matches
                .iter()
                .map(|matched| matched.index)
                .filter(show)
                .collect()
        } else {
            (0..compare.rows().len()).filter(show).collect()
        };
        let selected = self
            .selected
            .filter(|id| self.visible.contains(id))
            .or_else(|| {
                compare
                    .first_divergence()
                    .filter(|id| self.visible.contains(id))
            })
            .or_else(|| self.visible.first().copied());
        self.page = selected
            .and_then(|id| self.visible.iter().position(|&item| item == id))
            .unwrap_or_default()
            / ROWS;
        if self.selected != selected {
            self.select(selected);
        } else if prefer_match
            && let Some(sample) = selected.and_then(|index| self.match_sample(index))
        {
            self.sample = sample;
        }
    }

    fn match_sample(&self, index: usize) -> Option<usize> {
        let matches = &self.applied.as_ref()?.results.matches;
        let position = matches
            .binary_search_by_key(&index, |matched| matched.index)
            .ok()?;
        matches[position].sample
    }

    fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        self.sample = index
            .and_then(|index| self.match_sample(index))
            .unwrap_or_else(|| self.current().map_or(0, |(_, row)| row.sample));
    }

    fn page_rows(&self) -> &[usize] {
        let first = self.page * ROWS;
        &self.visible[first..(first + ROWS).min(self.visible.len())]
    }

    fn current(&self) -> Option<(&Comparison, &ComparisonRow)> {
        let compare = self.compare.as_deref()?;
        Some((compare, compare.rows().get(self.selected?)?))
    }

    fn selected_timing_anchor(&self) -> Option<ComparisonTimingAnchor> {
        let (compare, row) = self.current()?;
        compare.timing_anchor_at(row, self.sample)
    }

    fn unplaced_time_changes(&self) -> usize {
        let (Some(compare), Some(filter)) = (&self.compare, &self.applied) else {
            return 0;
        };
        let scope = self.scope();
        filter
            .results
            .unplaced
            .iter()
            .filter(|&&index| compare.row_in_scope(index, scope))
            .count()
    }

    fn selected_pair_matches_window(&self) -> bool {
        let Some(filter) = &self.applied else {
            return true;
        };
        let Some(window) = filter.spec.window else {
            return true;
        };
        self.current().is_some_and(|(compare, row)| {
            compare.evidence_matches_window(
                row,
                self.sample,
                &filter.spec.query,
                window,
                self.anchor,
            )
        })
    }

    pub(super) fn launch(
        &self,
        tab: TabId,
        idle: bool,
        has_repeat_source: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let mut actions = vec![KeyedView::new(
            "select-trace",
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| message(Action::Open(tab))))
                .content("Compare with failing trace…"),
        )];
        if has_repeat_source {
            actions.push(KeyedView::new(
                "original-trace",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| message(Action::OpenRepeat(tab))))
                    .content("Compare with original trace"),
            ));
        }
        KeyedView::new(
            "compare-traces",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(actions),
        )
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        mut header: Vec<KeyedView>,
        idle: bool,
        attach_pair: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(comparison) = &self.compare else {
            return StackPanel::new()
                .spacing(8.0)
                .margin(12.0)
                .keyed_children(header);
        };
        header.extend(coverage::notices(comparison));
        if let Some(notice) = coverage::preset_notice(comparison) {
            header.push(KeyedView::new(
                "capture-preset-mismatch",
                TextBlock::new()
                    .text_wrapping(TextWrapping::Wrap)
                    .text(notice),
            ));
        }
        if self.aggregate.open {
            return self.aggregate.view(tab, header, idle, ctx);
        }
        if self.timing_picker.open {
            return self.timing_picker.view(tab, comparison, header, idle, ctx);
        }
        header.push(KeyedView::new(
            "compare-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| message(Action::Back(tab))))
                        .content("Back to working trace"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| message(Action::Open(tab))))
                        .content("Choose another failing trace…"),
                    Button::new()
                        .automation_name("Swap working and failing traces")
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| message(Action::Swap(tab))))
                        .content("Swap runs"),
                    CheckBox::new()
                        .is_enabled(idle)
                        .is_checked(self.timing)
                        .on_is_checked_changed(
                            ctx.callback(move |checked| message(Action::Timing(tab, checked))),
                        )
                        .content("Include timing-only changes"),
                )),
        ));
        if self.timing {
            header.push(
                self.timing_input
                    .fields(tab, comparison.timing_thresholds(), idle, ctx),
            );
        }
        header.push(KeyedView::new(
            "compare-filter",
            Grid::new()
                .rows([GridLength::Auto, GridLength::Auto])
                .columns([GridLength::Star(1.0), GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .row_spacing(6.0)
                .children((
                    TextBox::new()
                        .grid_column_span(2)
                        .min_width(0.0)
                        .automation_name("Filter syscall changes")
                        .placeholder_text("Syscall, path, executable, or error")
                        .is_enabled(idle)
                        .text(&self.query)
                        .on_text_changed(
                            ctx.callback(move |text| message(Action::Query(tab, text))),
                        ),
                    Button::new()
                        .grid_column(2)
                        .is_enabled(
                            idle && (self
                                .applied
                                .as_ref()
                                .is_some_and(|filter| !filter.spec.query.is_empty())
                                || !self.query.trim().is_empty()),
                        )
                        .on_click(ctx.callback(move |_| message(Action::Filter(tab))))
                        .content("Apply change filter"),
                    self.match_filters(tab, idle, ctx),
                    StackPanel::new()
                        .grid_row(1)
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(4.0)
                        .children((
                            Button::new()
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| message(Action::Export(tab))))
                                .content("Export comparison…"),
                            Button::new()
                                .is_enabled(idle)
                                .automation_name(restore::LOAD_LABEL)
                                .on_click(ctx.callback(move |_| {
                                    message(Action::Restore(restore::Action::Open(tab)))
                                }))
                                .content(FontIcon::new().glyph("\u{e8b7}"))
                                .tooltip_with(crate::app::title_tools::below(restore::LOAD_LABEL)),
                        )),
                    Button::new()
                        .grid_row(1)
                        .grid_column(2)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            message(Action::Aggregate(aggregate::Action::Open(tab)))
                        }))
                        .content("Compare summaries"),
                )),
        ));
        header.push(self.time_window_input.view(
            tab,
            self.scope().time_window(),
            self.anchor,
            self.unplaced_time_changes(),
            idle,
            ctx,
        ));
        if let Some(notice) =
            limit_notice(comparison, self.scope().includes(ComparisonKind::Timing))
        {
            header.push(KeyedView::new(
                "comparison-limit",
                TextBlock::new()
                    .text(notice)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        header.extend(self.capture_reports(tab, comparison, idle, ctx));
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(12.0)
            .margin(12.0)
            .children((
                StackPanel::new().spacing(8.0).keyed_children(header),
                Grid::new()
                    .grid_row(1)
                    .columns([GridLength::Star(0.85), GridLength::Star(1.65)])
                    .column_spacing(16.0)
                    .children((
                        self.differences(tab, comparison, idle, ctx),
                        Border::new().grid_column(1).content(self.evidence(
                            tab,
                            comparison,
                            idle,
                            attach_pair,
                            ctx,
                        )),
                    )),
            ))
    }

    fn match_filters(&self, tab: TabId, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        StackPanel::new()
            .grid_row(1)
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                ComboBox::new()
                    .automation_name("Change type")
                    .is_enabled(idle)
                    .items_source(
                        std::iter::once("All change types".to_owned())
                            .chain(ComparisonKind::CHOICES.map(|kind| kind.label().to_owned()))
                            .collect::<Vec<_>>(),
                    )
                    .selected_index(Some(self.change_kind.map_or(0, |kind| {
                        1 + ComparisonKind::CHOICES
                            .iter()
                            .position(|option| *option == kind)
                            .unwrap()
                    })))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        match index {
                            Some(0) => message(Action::Kind(tab, None)),
                            Some(index) => ComparisonKind::CHOICES
                                .get(index - 1)
                                .map_or(Message::ControlIdle, |kind| {
                                    message(Action::Kind(tab, Some(*kind)))
                                }),
                            None => Message::ControlIdle,
                        }
                    })),
                ComboBox::new()
                    .automation_name("Alignment confidence")
                    .is_enabled(idle)
                    .items_source(
                        std::iter::once("All alignments".to_owned())
                            .chain(
                                ComparisonAlignment::CHOICES
                                    .map(|alignment| alignment.label().to_owned()),
                            )
                            .collect::<Vec<_>>(),
                    )
                    .selected_index(Some(self.alignment.map_or(0, |alignment| {
                        1 + ComparisonAlignment::CHOICES
                            .iter()
                            .position(|option| *option == alignment)
                            .unwrap()
                    })))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        match index {
                            Some(0) => message(Action::Alignment(tab, None)),
                            Some(index) => ComparisonAlignment::CHOICES
                                .get(index - 1)
                                .map_or(Message::ControlIdle, |alignment| {
                                    message(Action::Alignment(tab, Some(*alignment)))
                                }),
                            None => Message::ControlIdle,
                        }
                    })),
            ))
    }

    fn differences(
        &self,
        tab: TabId,
        compare: &Arc<Comparison>,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let first = self.page * ROWS;
        let window = self.page_rows();
        let row_ids: Arc<[usize]> = window.into();
        let comparison = compare.clone();
        let selected = window
            .iter()
            .position(|&index| Some(index) == self.selected);
        let first_divergence = compare.first_divergence();
        let count = self.visible.len();
        let prefix = if self.filter_active() {
            "matching "
        } else {
            ""
        };
        let label = if count == 1 {
            "change row"
        } else {
            "change rows"
        };
        let summary = format!(
            "{count} {prefix}{label} · Page {} of {}",
            self.page + 1,
            count.div_ceil(ROWS).max(1)
        );
        let list = ListView::new()
            .grid_row(1)
            .automation_name("Trace differences")
            .selected_index(selected)
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|offset| row_ids.get(offset))
                    .map_or(Message::ControlIdle, |&id| {
                        message(Action::Select(tab, comparison.clone(), id))
                    })
            }))
            .collection_slot(
                ListViewSlot::Items,
                window.iter().map(|&index| {
                    let row = &compare.rows()[index];
                    let resource = row.resource.chars().take(126).collect::<String>();
                    let lead = if Some(index) == first_divergence {
                        "First divergence · "
                    } else {
                        ""
                    };
                    let uncertain = if row.uncertain && row.kind != ComparisonKind::Unaligned {
                        " · Match uncertain"
                    } else {
                        ""
                    };
                    let mut label = format!(
                        "{lead}{} · {} · {}{uncertain}",
                        row.kind.label(),
                        row.call,
                        safe_text(&resource)
                    );
                    if let Some(pids) = process_scope::label(row.pids) {
                        label.push_str(" · ");
                        label.push_str(&pids);
                    }
                    KeyedView::new(
                        index.to_string(),
                        ListViewItem::new().automation_name(&label).content(
                            TextBlock::new()
                                .text(label)
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                    )
                }),
            );
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(6.0)
            .children((
                StackPanel::new().spacing(6.0).children((
                    self.process_filter.view(tab, idle, ctx),
                    TextBlock::new()
                        .text(summary)
                        .text_wrapping(TextWrapping::Wrap),
                    navigation(
                        "difference page",
                        idle && self.page > 0,
                        idle && first + ROWS < self.visible.len(),
                        ctx.callback(move |_| message(Action::Page(tab, false))),
                        ctx.callback(move |_| message(Action::Page(tab, true))),
                    ),
                )),
                list,
            ))
    }

    fn evidence(
        &self,
        tab: TabId,
        compare: &Comparison,
        idle: bool,
        attach_pair: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let current = self.current().map(|(_, row)| row);
        let mut heading = Vec::new();
        if let Some(row) = current {
            let [left, right] = row.counts();
            heading.push(KeyedView::new(
                "summary",
                TextBlock::new()
                    .font_size(16.0)
                    .text(format!(
                        "{} · {}",
                        row.kind.label(),
                        safe_text(&row.process)
                    ))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            heading.push(KeyedView::new(
                "counts",
                TextBlock::new().text(format!(
                    "Working {left} · Failing {right} · Count delta {:+}",
                    right as i64 - left as i64
                )),
            ));
            if row.result_changes != 0 {
                let [before, after] = row
                    .result
                    .each_ref()
                    .map(|value| value.as_deref().unwrap_or("Unavailable"));
                heading.push(KeyedView::new(
                    "results",
                    TextBlock::new()
                        .text(format!(
                            "Result {} → {} · {} changed",
                            safe_text(before),
                            safe_text(after),
                            row.result_changes
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if let [Some(before), Some(after)] = row.durations {
                heading.push(KeyedView::new(
                    "duration",
                    TextBlock::new().text(format!(
                        "Total call duration delta {:+.3} ms",
                        delta(before, after)
                    )),
                ));
            }
            if let [Some(before), Some(after)] = [0, 1].map(|side| {
                compare
                    .event(row, side, self.sample)
                    .and_then(|event| compare.traces()[side].events()[event].duration)
            }) {
                heading.push(KeyedView::new(
                    "sample-duration",
                    TextBlock::new().text(format!(
                        "Selected call duration delta {:+.3} ms",
                        delta(before, after)
                    )),
                ));
            }
            heading.push(KeyedView::new(
                "evidence-position",
                TextBlock::new().text(format!(
                    "Evidence {} of {}",
                    self.sample + 1,
                    row.evidence_count()
                )),
            ));
            if !self.selected_pair_matches_window() {
                heading.push(KeyedView::new(
                    "evidence-outside-time-window",
                    TextBlock::new()
                        .text("This pair falls outside the applied change filters.")
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            heading.push(KeyedView::new(
                "evidence-pages",
                navigation(
                    "comparison evidence",
                    idle && self.sample > 0,
                    idle && self.sample + 1 < row.evidence_count(),
                    ctx.callback(move |_| message(Action::Evidence(tab, false))),
                    ctx.callback(move |_| message(Action::Evidence(tab, true))),
                ),
            ));
            heading.push(KeyedView::new(
                "review-with-openrouter",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.)
                    .children((
                        Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| message(Action::OpenRouter(tab, false))))
                            .content("Review comparison with OpenRouter…"),
                        title_tools::button("Review comparison with aliases…")
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| message(Action::OpenRouter(tab, true))))
                            .content(FontIcon::new().glyph("\u{ea18}").tooltip_with(
                                title_tools::below("Review with aliases · Replace resource names, executable names and PIDs in this draft and follow-ups"),
                            )),
                        attach_pair.unwrap_or_else(View::empty),
                    )),
            ));
        } else {
            let text = if compare.rows().is_empty() {
                "No differences found in the available records."
            } else if self.filter_active() {
                "No changes match the filter."
            } else {
                "Timing-only changes are available."
            };
            heading.push(KeyedView::new(
                "equal",
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let selected_anchor = self.selected_timing_anchor();
        heading.push(KeyedView::new(
            "timing-reference-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(
                            idle && selected_anchor.is_some() && selected_anchor != self.anchor,
                        )
                        .on_click(ctx.callback(move |_| message(Action::SetTimingAnchor(tab))))
                        .content("Use selected pair as time zero"),
                    Button::new()
                        .is_enabled(idle && self.anchor.is_some())
                        .on_click(ctx.callback(move |_| message(Action::ClearTimingAnchor(tab))))
                        .content("Use run starts"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            message(Action::TimingPicker(timing_picker::Action::Open(tab)))
                        }))
                        .content("Find timing reference…"),
                )),
        ));
        if let Some(anchor) = self.anchor {
            heading.push(KeyedView::new(
                "timing-reference",
                TextBlock::new()
                    .text(report::timing_reference(compare, anchor))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(6.0)
            .children((
                StackPanel::new().spacing(4.0).keyed_children(heading),
                Grid::new()
                    .grid_row(1)
                    .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                    .column_spacing(12.0)
                    .children((
                        self.evidence_column(tab, compare, current, 0, idle, ctx),
                        Border::new()
                            .grid_column(1)
                            .content(self.evidence_column(tab, compare, current, 1, idle, ctx)),
                    )),
            ))
    }

    fn evidence_column(
        &self,
        tab: TabId,
        compare: &Comparison,
        row: Option<&ComparisonRow>,
        side: usize,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let trace = &compare.traces()[side];
        let first = trace.first_path();
        let name = first
            .file_name()
            .unwrap_or(first.as_os_str())
            .to_string_lossy();
        let label = if side == 0 { "Working" } else { "Failing" };
        let automation_id = if side == 0 {
            "comparison-working-original"
        } else {
            "comparison-failing-original"
        };
        let can_open = row.is_some_and(|row| compare.event(row, side, self.sample).is_some());
        let evidence = row.map_or_else(String::new, |row| {
            evidence_text(compare, row, side, self.sample, self.anchor)
        });
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(6.0)
            .children((
                TextBlock::new()
                    .font_size(16.0)
                    .text(format!("{label} · {}", safe_text(&name)))
                    .text_wrapping(TextWrapping::Wrap),
                Button::new()
                    .grid_row(1)
                    .is_enabled(idle && can_open)
                    .on_click(ctx.callback(move |_| message(Action::OpenEvidence(tab, side))))
                    .content(if side == 0 {
                        "Open working evidence"
                    } else {
                        "Open failing evidence"
                    }),
                ScrollViewer::new().grid_row(2).content(
                    TextBlock::new()
                        .automation_id(automation_id)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(evidence),
                ),
            ))
    }
}

fn evidence_text(
    compare: &Comparison,
    row: &ComparisonRow,
    side: usize,
    sample: usize,
    anchor: Option<ComparisonTimingAnchor>,
) -> String {
    let Some(event) = compare.event(row, side, sample) else {
        return "No corresponding call in this run.".into();
    };
    let trace = &compare.traces()[side];
    let mut evidence = String::new();
    if let Some(timing) = timing_text(compare, anchor, side, event) {
        let _ = writeln!(evidence, "{timing}");
    }
    if let Some(duration) = trace.events()[event].duration {
        let _ = writeln!(
            evidence,
            "Call duration {:.3} ms",
            duration as f64 / 1_000_000.0
        );
    }
    if let Some(pid) = trace.events()[event].pid {
        let _ = writeln!(evidence, "{}", actor_label(trace, Some(pid)));
    }
    for raw in trace.events()[event].originals() {
        append_raw(&mut evidence, trace, raw);
    }
    evidence
}

fn timing_text(
    compare: &Comparison,
    anchor: Option<ComparisonTimingAnchor>,
    side: usize,
    event: usize,
) -> Option<String> {
    Some(match anchor {
        Some(anchor) => format!(
            "{:+.3} ms from timing reference",
            compare.offset_from_anchor_ns(anchor, side, event)? as f64 / 1_000_000.0
        ),
        None => format!(
            "+{:.3} ms from run start",
            compare.traces()[side].relative_start(event)? as f64 / 1_000_000.0
        ),
    })
}
